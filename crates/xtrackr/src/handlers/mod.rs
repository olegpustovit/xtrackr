//! HTTP handlers, shared state, errors and input helpers.
pub mod account;
pub mod assets;
pub mod auth;
pub mod collect;
#[cfg(feature = "oidc")]
pub mod oidc;
pub mod report;
pub mod webhook;

use std::borrow::Cow;
use std::fmt;
use std::sync::Arc;

use axum::Json;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde::de::{Deserializer, Visitor};
use sqlx::PgPool;
use tokio_util::task::TaskTracker;
use uuid::Uuid;
use xtrackr_core::components::account::{AccountError, Accounts, SiteDirectory};
use xtrackr_core::components::event::Ingest;
use xtrackr_core::components::identity::{IdentifierKind, Identity, IdentityError, Resolution};

use crate::config::{Config, PublicUrl};
use auth::IdCookie;

pub struct App {
    pub pool: PgPool,
    pub ingest: Ingest,
    pub identity: Identity,
    pub accounts: Accounts,
    /// Site host -> tenant, for ingest.
    pub sites: SiteDirectory,
    /// Background work that must finish before shutdown (identity merges).
    pub tracker: TaskTracker,
    pub id_cookie: IdCookie,
    pub public: PublicUrl,
    pub signup_open: bool,
    pub session_days: u32,
    /// None when OIDC is not configured or discovery failed.
    #[cfg(feature = "oidc")]
    pub oidc: Option<oidc::Oidc>,
    #[cfg(feature = "insights")]
    pub insights: crate::insights::Insights,
}

pub type AppState = Arc<App>;

impl App {
    pub fn new(
        config: &Config,
        pool: PgPool,
        ingest: Ingest,
        identity: Identity,
        sites: SiteDirectory,
        tracker: TaskTracker,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            #[cfg(feature = "insights")]
            insights: crate::insights::Insights::new(
                pool.clone(),
                xtrackr_insights::capture::WriterConfig {
                    queue: config.queue,
                    batch: config.batch,
                    flush: config.flush,
                },
                config.proxy_key.as_deref(),
                config.geo_db.as_deref(),
            ),
            accounts: Accounts::new(pool.clone()),
            pool,
            ingest,
            identity,
            sites,
            tracker,
            id_cookie: IdCookie::new(config.cookie_days, config.cookie_domain.as_deref())?,
            public: config.public.clone(),
            signup_open: config.signup_open,
            session_days: config.session_days,
            #[cfg(feature = "oidc")]
            oidc: None,
        })
    }

    /// The lower-case host and its tenant when `site` is registered.
    pub fn site<'a>(&self, site: &'a str) -> Option<(Cow<'a, str>, i64)> {
        let host = lower(site.trim());
        let tenant = self.sites.tenant_of(&host)?;
        Some((host, tenant))
    }

    /// Issuer of the OIDC provider in use.
    pub fn oidc_issuer(&self) -> Option<&str> {
        #[cfg(feature = "oidc")]
        return self.oidc.as_ref().map(|o| o.issuer.as_str());
        #[cfg(not(feature = "oidc"))]
        None
    }

    /// Sign-in button label of the OIDC provider in use.
    pub fn oidc_label(&self) -> Option<&str> {
        #[cfg(feature = "oidc")]
        return self.oidc.as_ref().map(|o| o.label.as_str());
        #[cfg(not(feature = "oidc"))]
        None
    }

    /// Identity resolution within one tenant.
    pub async fn identify(
        &self,
        tenant: i64,
        browsers: &[Uuid],
        ids: &[(IdentifierKind, &str)],
        at: DateTime<Utc>,
    ) -> Result<Resolution, IdentityError> {
        self.identity.identify(tenant, browsers, ids, at).await
    }
}

/// Lower-case without allocating when it already is.
fn lower(s: &str) -> Cow<'_, str> {
    if s.bytes().any(|b| b.is_ascii_uppercase()) {
        Cow::Owned(s.to_ascii_lowercase())
    } else {
        Cow::Borrowed(s)
    }
}

#[derive(Debug)]
pub enum ApiError {
    BadRequest(&'static str),
    Unauthorized(&'static str),
    Forbidden(&'static str),
    NotFound,
    Conflict(&'static str),
    Unavailable,
    Internal(anyhow::Error),
}

impl ApiError {
    pub const SIGNED_OUT: Self = Self::Unauthorized("not signed in");

    pub fn internal(context: &'static str, e: impl Into<anyhow::Error>) -> Self {
        Self::Internal(e.into().context(context))
    }
}

impl From<AccountError> for ApiError {
    fn from(e: AccountError) -> Self {
        match e {
            AccountError::InvalidEmail => Self::BadRequest("invalid email"),
            AccountError::WeakPassword => Self::BadRequest("password must be 10 to 256 characters"),
            AccountError::InvalidHost => Self::BadRequest("invalid site host"),
            AccountError::BadCredentials => Self::Unauthorized("Wrong email or password"),
            AccountError::Forbidden => Self::Forbidden("not allowed"),
            AccountError::NotFound => Self::NotFound,
            AccountError::Conflict => Self::Conflict("already exists"),
            e @ (AccountError::Hash | AccountError::Entropy | AccountError::Db(_)) => {
                Self::internal("account", e)
            }
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, msg) = match self {
            Self::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
            Self::Unauthorized(m) => (StatusCode::UNAUTHORIZED, m),
            Self::Forbidden(m) => (StatusCode::FORBIDDEN, m),
            Self::NotFound => (StatusCode::NOT_FOUND, "not found"),
            Self::Conflict(m) => (StatusCode::CONFLICT, m),
            Self::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, "busy, retry later"),
            Self::Internal(e) => {
                // Final boundary: logged once here.
                tracing::error!(error = format!("{e:#}"), "request failed");
                (StatusCode::INTERNAL_SERVER_ERROR, "internal error")
            }
        };
        (
            status,
            [(header::CACHE_CONTROL, "no-store")],
            Json(serde_json::json!({ "error": msg })),
        )
            .into_response()
    }
}

/// Decode a JSON body regardless of its content type (the snippet sends text/plain).
pub fn parse<'a, T: Deserialize<'a>>(body: &'a [u8]) -> Result<T, ApiError> {
    serde_json::from_slice(body).map_err(|_| ApiError::BadRequest("invalid JSON"))
}

/// A JSON string borrowed from the request body when it has no escapes, owned otherwise.
#[derive(Debug)]
pub struct Text<'a>(pub Cow<'a, str>);

impl<'de: 'a, 'a> Deserialize<'de> for Text<'a> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Cow<'de, str>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a string")
            }
            fn visit_borrowed_str<E>(self, v: &'de str) -> Result<Self::Value, E> {
                Ok(Cow::Borrowed(v))
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(Cow::Owned(v.to_owned()))
            }
        }
        d.deserialize_str(V).map(Text)
    }
}

impl std::ops::Deref for Text<'_> {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

pub const NAME_MAX: usize = 64;
pub const PATH_MAX: usize = 512;
pub const UTM_MAX: usize = 128;
pub const ORDER_MAX: usize = 128;
const EMAIL_MAX: usize = 254;
const PHONE_MAX: usize = 32;

/// Longest prefix of at most `max` bytes that ends on a char boundary.
pub fn clip(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Trimmed, control characters removed (PostgreSQL text cannot hold NUL), clipped to `max` bytes.
/// None when nothing is left.
pub fn text(s: &str, max: usize) -> Option<String> {
    let s = s.trim();
    let out = if s.chars().any(char::is_control) {
        let cleaned: String = s.chars().filter(|c| !c.is_control()).collect();
        clip(cleaned.trim(), max).to_owned()
    } else {
        clip(s, max).trim_end().to_owned()
    };
    (!out.is_empty()).then_some(out)
}

pub fn opt_text(s: Option<&Text<'_>>, max: usize) -> Option<String> {
    s.and_then(|s| text(s, max))
}

/// ISO 4217 style: three ASCII letters, upper-cased.
pub fn currency(s: &str) -> Option<String> {
    let s = s.trim();
    (s.len() == 3 && s.bytes().all(|b| b.is_ascii_alphabetic())).then(|| s.to_ascii_uppercase())
}

/// Raw email and phone for identity resolution. Blank values are skipped; oversized ones are invalid.
pub fn identifiers<'a>(
    email: Option<&'a Text<'_>>,
    phone: Option<&'a Text<'_>>,
) -> Result<Vec<(IdentifierKind, &'a str)>, ApiError> {
    let mut out = Vec::with_capacity(2);
    for (kind, value, max) in [
        (IdentifierKind::Email, email, EMAIL_MAX),
        (IdentifierKind::Phone, phone, PHONE_MAX),
    ] {
        let Some(v) = value.map(|v| v.trim()).filter(|v| !v.is_empty()) else {
            continue;
        };
        if v.len() > max {
            return Err(ApiError::BadRequest("identifier too long"));
        }
        out.push((kind, v));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The paper build reads no client IP: no IP header or socket address appears in its sources
    /// (src/insights.rs is not compiled without the feature).
    #[cfg(not(feature = "insights"))]
    #[test]
    fn paper_build_reads_no_client_ip() {
        let sources = [
            include_str!("../main.rs"),
            include_str!("../bootstrap.rs"),
            include_str!("../config.rs"),
            include_str!("../routes.rs"),
            include_str!("../user.rs"),
            include_str!("mod.rs"),
            include_str!("account.rs"),
            include_str!("assets.rs"),
            include_str!("auth.rs"),
            include_str!("collect.rs"),
            include_str!("oidc.rs"),
            include_str!("report.rs"),
            include_str!("webhook.rs"),
        ];
        // Split so this test does not match itself.
        let needles = [
            ["connecting", "-ip"],
            ["client", "-ip"],
            ["x-forwarded", "-for"],
            ["x-real", "-ip"],
            ["Connect", "Info"],
            ["remote", "_addr"],
            ["peer", "_addr"],
        ];
        for needle in needles.map(|n| n.concat()) {
            for src in sources {
                assert!(
                    !src.to_ascii_lowercase()
                        .contains(&needle.to_ascii_lowercase()),
                    "{needle}"
                );
            }
        }
    }

    #[test]
    fn clip_keeps_char_boundaries() {
        assert_eq!(clip("abc", 5), "abc");
        assert_eq!(clip("abcdef", 3), "abc");
        assert_eq!(clip("aé", 2), "a");
        assert_eq!(clip("ééé", 5), "éé");
    }

    #[test]
    fn text_trims_clips_and_strips_controls() {
        assert_eq!(text("  /a  ", 10).as_deref(), Some("/a"));
        assert_eq!(text("/a\0b\n", 10).as_deref(), Some("/ab"));
        assert_eq!(text("abcdef", 4).as_deref(), Some("abcd"));
        assert_eq!(text(" \t ", 4), None);
        assert_eq!(text("", 4), None);
    }

    #[test]
    fn currency_rules() {
        assert_eq!(currency("eur").as_deref(), Some("EUR"));
        assert_eq!(currency(" USD ").as_deref(), Some("USD"));
        assert_eq!(currency("EURO"), None);
        assert_eq!(currency("E1R"), None);
        assert_eq!(currency("€"), None);
    }

    #[test]
    fn text_borrows_without_escapes() {
        let v: Vec<Text> = serde_json::from_str(r#"["plain","esc\"aped"]"#).unwrap();
        assert!(matches!(v[0].0, Cow::Borrowed("plain")));
        assert!(matches!(&v[1].0, Cow::Owned(s) if s == "esc\"aped"));
        let o: Option<Text> = serde_json::from_str(r#""x""#).unwrap();
        assert!(matches!(o.map(|t| t.0), Some(Cow::Borrowed("x"))));
    }

    #[test]
    fn lower_borrows_when_already_lower() {
        assert!(matches!(lower("example.com"), Cow::Borrowed("example.com")));
        assert_eq!(lower("Example.COM"), "example.com");
    }

    #[test]
    fn identifier_rules() {
        let e = Text(Cow::Borrowed(" a@b.c "));
        let blank = Text(Cow::Borrowed("  "));
        let ids = identifiers(Some(&e), Some(&blank)).unwrap();
        assert_eq!(ids, [(IdentifierKind::Email, "a@b.c")]);
        let long = Text(Cow::Owned("1".repeat(40)));
        assert!(identifiers(None, Some(&long)).is_err());
    }
}
