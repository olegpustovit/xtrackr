//! HTTP handlers, shared state, errors and input helpers.
pub mod admin;
pub mod assets;
pub mod auth;
pub mod collect;
pub mod webhook;

use std::borrow::Cow;
use std::fmt;
use std::sync::Arc;

use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde::de::{Deserializer, Visitor};
use sqlx::PgPool;
use tokio_util::task::TaskTracker;
use xtrackr_core::components::event::Ingest;
use xtrackr_core::components::identity::{IdentifierKind, Identity};

use crate::config::Config;
use auth::{IdCookie, Keys};

pub struct App {
    pub pool: PgPool,
    pub ingest: Ingest,
    pub identity: Identity,
    /// Background work that must finish before shutdown (identity merges).
    pub tracker: TaskTracker,
    pub keys: Keys,
    pub id_cookie: IdCookie,
    sites: Box<[String]>,
}

pub type AppState = Arc<App>;

impl App {
    pub fn new(
        config: &Config,
        pool: PgPool,
        ingest: Ingest,
        identity: Identity,
        tracker: TaskTracker,
    ) -> anyhow::Result<AppState> {
        Ok(Arc::new(Self {
            pool,
            ingest,
            identity,
            tracker,
            keys: Keys::new(
                &config.id_key,
                &config.admin_token,
                config.webhook_token.as_deref(),
            )?,
            id_cookie: IdCookie::new(config.cookie_days, config.cookie_domain.as_deref())?,
            sites: config.sites.clone().into_boxed_slice(),
        }))
    }

    /// The configured (canonical) host when `site` is allowed.
    pub fn site(&self, site: &str) -> Option<&str> {
        find_site(&self.sites, site)
    }
}

fn find_site<'s>(sites: &'s [String], site: &str) -> Option<&'s str> {
    sites
        .iter()
        .find(|s| s.eq_ignore_ascii_case(site))
        .map(String::as_str)
}

#[derive(Debug)]
pub enum ApiError {
    BadRequest(&'static str),
    Unauthorized,
    NotFound,
    Unavailable,
    Internal(anyhow::Error),
}

impl ApiError {
    pub fn internal(context: &'static str, e: impl Into<anyhow::Error>) -> Self {
        Self::Internal(e.into().context(context))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, msg) = match self {
            Self::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
            Self::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized"),
            Self::NotFound => (StatusCode::NOT_FOUND, "not found"),
            Self::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, "busy, retry later"),
            Self::Internal(e) => {
                // Final boundary: logged once here.
                tracing::error!(error = format!("{e:#}"), "request failed");
                (StatusCode::INTERNAL_SERVER_ERROR, "internal error")
            }
        };
        (status, [(header::CACHE_CONTROL, "no-store")], msg).into_response()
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
    fn site_lookup_is_case_insensitive_and_canonical() {
        let sites = ["example.com".to_owned()];
        assert_eq!(find_site(&sites, "Example.COM"), Some("example.com"));
        assert_eq!(find_site(&sites, "evil.com"), None);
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
