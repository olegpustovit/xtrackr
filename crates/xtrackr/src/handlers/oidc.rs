//! OIDC sign-in (e.g. Microapps ID): start, callback and account linking.
//! The flow state lives in the sealed, short-lived xt_oidc cookie; xt_oidc_link marks a linking flow.
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, RawQuery, State};
use axum::http::header::{CACHE_CONTROL, LOCATION, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use hmac::{Hmac, Mac};
use oidc_login::{Claims, Flow, Provider};
use serde::Deserialize;
use sha2::Sha256;
use xtrackr_core::components::account::AccountError;

use super::account::{new_session, workspace_name};
use super::auth::{cookie, current_user};
use super::{ApiError, AppState, clip};
use crate::config::Config;

const FLOW_COOKIE: &str = "xt_oidc";
const LINK_COOKIE: &str = "xt_oidc_link";
const ATTRS: &str = "; Max-Age=600; Path=/auth/oidc; HttpOnly; Secure; SameSite=Lax";
const CLEAR_ATTRS: &str = "=; Max-Age=0; Path=/auth/oidc; HttpOnly; Secure; SameSite=Lax";
const FAILED: &str = "failed";

pub struct Oidc {
    provider: Provider,
    pub issuer: String,
    pub label: String,
    /// HMAC(ID_KEY, "oidc-flow"): seals the flow cookie.
    key: [u8; 32],
}

/// Discover the configured provider. None when OIDC is off or discovery fails (logged once).
pub async fn setup(config: &Config) -> Option<Oidc> {
    let c = config.oidc.as_ref()?;
    let provider = Provider::discover(oidc_login::Config {
        issuer: c.issuer.clone(),
        client_id: c.client_id.clone(),
        client_secret: c.client_secret.clone(),
        redirect_uri: format!("{}/auth/oidc/callback", config.public.base),
        scopes: vec!["email".into(), "profile".into()],
    })
    .await;
    match provider {
        Ok(provider) => Some(Oidc {
            provider,
            issuer: c.issuer.clone(),
            label: c.label.clone(),
            key: flow_key(&config.id_key),
        }),
        Err(e) => {
            tracing::error!(error = %e, issuer = %c.issuer, "OIDC discovery failed; running without OIDC sign-in");
            None
        }
    }
}

fn flow_key(id_key: &[u8]) -> [u8; 32] {
    // HMAC takes keys of any length.
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(id_key).unwrap_or_else(|_| unreachable!());
    m.update(b"oidc-flow");
    m.finalize().into_bytes().into()
}

/// GET /auth/oidc/start[?link=1]
pub async fn start(
    State(app): State<AppState>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Result<Response, ApiError> {
    let oidc = app.oidc.as_ref().ok_or(ApiError::NotFound)?;
    let link = query.is_some_and(|q| q.split('&').any(|p| p == "link=1"));
    if link && current_user(&app, &headers).await?.is_none() {
        return Err(ApiError::SIGNED_OUT);
    }
    let (url, flow) = oidc.provider.begin(Utc::now().timestamp());
    let flow = header(format!("{FLOW_COOKIE}={}{ATTRS}", flow.seal(&oidc.key)))?;
    let link = header(if link {
        format!("{LINK_COOKIE}=1{ATTRS}")
    } else {
        format!("{LINK_COOKIE}{CLEAR_ATTRS}")
    })?;
    Ok(found(header(url)?, [flow, link]))
}

#[derive(Deserialize)]
pub struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
}

/// GET /auth/oidc/callback: always redirects to the dashboard, with ?error=<code> on failure.
pub async fn callback(
    State(app): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<CallbackQuery>, QueryRejection>,
) -> Response {
    let Some(oidc) = app.oidc.as_ref() else {
        return ApiError::NotFound.into_response();
    };
    let (location, session) = match finish(&app, oidc, &headers, query).await {
        Ok(session) => (format!("{}/dashboard/", app.public.base), session),
        Err(code) => (format!("{}/dashboard/?error={code}", app.public.base), None),
    };
    let clear = [FLOW_COOKIE, LINK_COOKIE].map(|n| header(format!("{n}{CLEAR_ATTRS}")));
    let (Ok(location), [Ok(a), Ok(b)]) = (header(location), clear) else {
        return ApiError::internal("OIDC redirect", anyhow::anyhow!("invalid header"))
            .into_response();
    };
    found(location, [a, b].into_iter().chain(session))
}

/// Ok(Some(cookie)) for a new session, Ok(None) after linking, Err(code) for the dashboard.
async fn finish(
    app: &AppState,
    oidc: &Oidc,
    headers: &HeaderMap,
    query: Result<Query<CallbackQuery>, QueryRejection>,
) -> Result<Option<HeaderValue>, &'static str> {
    let flow = cookie(headers, FLOW_COOKIE)
        .and_then(|v| Flow::open(v, &oidc.key).ok())
        .ok_or(FAILED)?;
    let linking = cookie(headers, LINK_COOKIE) == Some("1");
    let Ok(Query(CallbackQuery {
        code: Some(code),
        state: Some(state),
    })) = query
    else {
        return Err(FAILED);
    };
    let now = Utc::now();
    let claims = oidc
        .provider
        .finish(&flow, &code, &state, now.timestamp())
        .await
        .map_err(|e| {
            tracing::warn!(error = %e, "OIDC sign-in rejected");
            FAILED
        })?;
    let existing = app
        .accounts
        .user_by_identity(&oidc.issuer, &claims.subject)
        .await
        .map_err(logged)?;

    if linking {
        let user = current_user(app, headers)
            .await
            .map_err(logged)?
            .ok_or(FAILED)?;
        return match existing {
            Some(u) if u.id == user.id => Ok(None),
            Some(_) => Err("already_linked"),
            None => match app
                .accounts
                .link_identity(user.id, &oidc.issuer, &claims.subject, now)
                .await
            {
                Ok(()) => Ok(None),
                Err(AccountError::Conflict) => Err("already_linked"),
                Err(e) => Err(logged(e)),
            },
        };
    }

    let user = match existing {
        Some(u) => u,
        None if !app.signup_open => return Err("not_linked"),
        None if !claims.email_verified => return Err("email_unverified"),
        None => {
            let preferred = preferred_username(&claims);
            let workspace = workspace_name(&format!("{preferred}'s workspace")).map_err(logged)?;
            app.accounts
                .sign_up_external(&preferred, &oidc.issuer, &claims.subject, &workspace, now)
                .await
                .map_err(logged)?
        }
    };
    new_session(app, user.id, now)
        .await
        .map(Some)
        .map_err(logged)
}

/// Rendering an ApiError logs internal errors once; the browser only gets "failed".
fn logged(e: impl Into<ApiError>) -> &'static str {
    drop(e.into().into_response());
    FAILED
}

/// preferred_username, else the email local part, reduced to username characters; "user" when too short.
fn preferred_username(c: &Claims) -> String {
    let raw = c
        .preferred_username
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| c.email.as_deref().and_then(|e| e.split('@').next()))
        .unwrap_or("user");
    let kept: String = raw
        .chars()
        .map(|ch| ch.to_ascii_lowercase())
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
        .collect();
    // Room for a "-N" suffix within 32.
    let name = clip(kept.trim_start_matches(['.', '_', '-']), 28);
    if name.len() < 3 {
        "user".to_owned()
    } else {
        name.to_owned()
    }
}

fn header(v: String) -> Result<HeaderValue, ApiError> {
    HeaderValue::try_from(v).map_err(|e| ApiError::internal("OIDC header", e))
}

/// 302 with cookies.
fn found(location: HeaderValue, cookies: impl IntoIterator<Item = HeaderValue>) -> Response {
    let mut res = (
        StatusCode::FOUND,
        [
            (LOCATION, location),
            (CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ],
    )
        .into_response();
    for c in cookies {
        res.headers_mut().append(SET_COOKIE, c);
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claims(preferred: Option<&str>, email: Option<&str>) -> Claims {
        Claims {
            issuer: "https://id.example.com".into(),
            subject: "s".into(),
            email: email.map(Into::into),
            email_verified: true,
            name: None,
            preferred_username: preferred.map(Into::into),
        }
    }

    #[test]
    fn flow_key_is_hmac_of_label() {
        let key = b"0123456789abcdef0123456789abcdef";
        let mut m = <Hmac<Sha256> as Mac>::new_from_slice(key).unwrap();
        m.update(b"oidc-flow");
        let want: [u8; 32] = m.finalize().into_bytes().into();
        assert_eq!(flow_key(key), want);
        assert_ne!(flow_key(b"another key, another flow secret!"), want);
    }

    #[test]
    fn preferred_username_fallbacks() {
        assert_eq!(
            preferred_username(&claims(Some("Oleg"), Some("x@y.z"))),
            "oleg"
        );
        assert_eq!(
            preferred_username(&claims(Some(" "), Some("Jane.Doe@y.z"))),
            "jane.doe"
        );
        assert_eq!(preferred_username(&claims(Some("Олег P"), None)), "user");
        assert_eq!(preferred_username(&claims(None, None)), "user");
        assert_eq!(preferred_username(&claims(Some("__ab_cd"), None)), "ab_cd");
        assert_eq!(
            preferred_username(&claims(Some(&"a".repeat(40)), None)).len(),
            28
        );
    }

    #[test]
    fn redirect_sets_every_cookie() {
        let res = found(
            HeaderValue::from_static("https://id.example.com/auth"),
            [
                HeaderValue::from_static("a=1"),
                HeaderValue::from_static("b=2"),
            ],
        );
        assert_eq!(res.status(), StatusCode::FOUND);
        assert_eq!(res.headers().get_all(SET_COOKIE).iter().count(), 2);
        assert_eq!(
            format!("{FLOW_COOKIE}=v{ATTRS}"),
            "xt_oidc=v; Max-Age=600; Path=/auth/oidc; HttpOnly; Secure; SameSite=Lax"
        );
    }
}
