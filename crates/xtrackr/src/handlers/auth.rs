//! Cookies, dashboard sessions, the signed-in user extractor and the CSRF guard.
use axum::extract::{FromRequestParts, Request, State};
use axum::http::header::{CONTENT_TYPE, COOKIE, ORIGIN};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Method};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use uuid::Uuid;
use xtrackr_core::components::account::User;

use super::{ApiError, AppState};

pub const ID_COOKIE: &str = "xt_id";
pub const SESSION_COOKIE: &str = "xt_session";
const SESSION_CLEAR: &str = "xt_session=; Max-Age=0; Path=/; HttpOnly; Secure; SameSite=Lax";

/// Set-Cookie for a new dashboard session.
pub fn session_cookie(
    token: &str,
    days: u32,
) -> Result<HeaderValue, axum::http::header::InvalidHeaderValue> {
    HeaderValue::try_from(format!(
        "{SESSION_COOKIE}={token}; Max-Age={}; Path=/; HttpOnly; Secure; SameSite=Lax",
        u64::from(days) * 86_400
    ))
}

pub fn session_clear() -> HeaderValue {
    HeaderValue::from_static(SESSION_CLEAR)
}

/// The user of the request's session cookie, if it is live.
pub async fn current_user(app: &AppState, headers: &HeaderMap) -> Result<Option<User>, ApiError> {
    match cookie(headers, SESSION_COOKIE) {
        Some(token) if !token.is_empty() => {
            Ok(app.accounts.session_user(token, Utc::now()).await?)
        }
        _ => Ok(None),
    }
}

/// The signed-in user; 401 otherwise.
pub struct SignedIn(pub User);

impl FromRequestParts<AppState> for SignedIn {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &AppState) -> Result<Self, ApiError> {
        current_user(app, &parts.headers)
            .await?
            .map(SignedIn)
            .ok_or(ApiError::SIGNED_OUT)
    }
}

/// CSRF guard for /api: state-changing requests must be JSON and, when an Origin is sent, same-origin.
pub async fn csrf(State(app): State<AppState>, req: Request, next: Next) -> Response {
    match check_csrf(req.method(), req.headers(), &app.public.origin) {
        Ok(()) => next.run(req).await,
        Err(e) => e.into_response(),
    }
}

fn check_csrf(method: &Method, headers: &HeaderMap, origin: &str) -> Result<(), ApiError> {
    if matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return Ok(());
    }
    let json = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json"));
    if !json {
        return Err(ApiError::Forbidden(
            "expected Content-Type: application/json",
        ));
    }
    match headers.get(ORIGIN) {
        Some(o) if !o.as_bytes().eq_ignore_ascii_case(origin.as_bytes()) => {
            Err(ApiError::Forbidden("cross-origin request"))
        }
        _ => Ok(()),
    }
}

/// First value of cookie `name` across all Cookie headers.
pub fn cookie<'h>(headers: &'h HeaderMap, name: &str) -> Option<&'h str> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|pair| {
            let (k, v) = pair.trim().split_once('=')?;
            (k.trim() == name).then(|| v.trim().trim_matches('"'))
        })
}

/// The browser ID cookie: attributes are fixed at startup.
pub struct IdCookie {
    attrs: String,
    clear: HeaderValue,
}

impl IdCookie {
    pub fn new(days: u32, domain: Option<&str>) -> anyhow::Result<Self> {
        let domain = domain.map(|d| format!("; Domain={d}")).unwrap_or_default();
        let attrs = format!(
            "; Max-Age={}; Path=/{domain}; HttpOnly; Secure; SameSite=Lax",
            u64::from(days) * 86_400
        );
        let clear = HeaderValue::try_from(format!(
            "{ID_COOKIE}=; Max-Age=0; Path=/{domain}; HttpOnly; Secure; SameSite=Lax"
        ))?;
        let cookie = Self { attrs, clear };
        cookie.set(Uuid::nil())?;
        Ok(cookie)
    }

    pub fn set(&self, id: Uuid) -> Result<HeaderValue, axum::http::header::InvalidHeaderValue> {
        HeaderValue::try_from(format!("{ID_COOKIE}={id}{}", self.attrs))
    }

    pub fn clear(&self) -> HeaderValue {
        self.clear.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.append(
                axum::http::HeaderName::from_bytes(k.as_bytes()).unwrap(),
                HeaderValue::from_str(v).unwrap(),
            );
        }
        h
    }

    #[test]
    fn session_cookie_attributes() {
        assert_eq!(
            session_cookie("tok", 30).unwrap().to_str().unwrap(),
            "xt_session=tok; Max-Age=2592000; Path=/; HttpOnly; Secure; SameSite=Lax"
        );
        assert!(
            session_clear()
                .to_str()
                .unwrap()
                .starts_with("xt_session=; Max-Age=0; Path=/;")
        );
    }

    #[test]
    fn csrf_rules() {
        let origin = "https://xt.example.com";
        let ok = |m: Method, h: &[(&str, &str)]| check_csrf(&m, &headers(h), origin).is_ok();
        assert!(ok(Method::GET, &[]));
        assert!(ok(Method::POST, &[("content-type", "application/json")]));
        assert!(ok(
            Method::DELETE,
            &[
                ("content-type", "Application/JSON; charset=utf-8"),
                ("origin", "https://XT.example.com")
            ]
        ));
        assert!(!ok(Method::POST, &[]));
        assert!(!ok(Method::POST, &[("content-type", "text/plain")]));
        assert!(!ok(
            Method::POST,
            &[("content-type", "application/x-www-form-urlencoded")]
        ));
        for bad in [
            "https://evil.com",
            "null",
            "https://xt.example.com:444",
            "http://xt.example.com",
        ] {
            assert!(
                !ok(
                    Method::POST,
                    &[("content-type", "application/json"), ("origin", bad)]
                ),
                "{bad}"
            );
        }
    }

    #[test]
    fn cookie_lookup() {
        let h = headers(&[("cookie", "a=1; xt_id=abc"), ("cookie", "xt_id=late")]);
        assert_eq!(cookie(&h, "xt_id"), Some("abc"));
        assert_eq!(cookie(&h, "a"), Some("1"));
        assert_eq!(cookie(&h, "xt"), None);
    }

    #[test]
    fn id_cookie_attributes() {
        let id = Uuid::nil();
        let c = IdCookie::new(400, None).unwrap();
        assert_eq!(
            c.set(id).unwrap().to_str().unwrap(),
            format!("xt_id={id}; Max-Age=34560000; Path=/; HttpOnly; Secure; SameSite=Lax")
        );
        assert_eq!(
            c.clear().to_str().unwrap(),
            "xt_id=; Max-Age=0; Path=/; HttpOnly; Secure; SameSite=Lax"
        );
        let d = IdCookie::new(1, Some("example.com")).unwrap();
        assert!(
            d.set(id)
                .unwrap()
                .to_str()
                .unwrap()
                .contains("; Path=/; Domain=example.com; HttpOnly")
        );
    }
}
