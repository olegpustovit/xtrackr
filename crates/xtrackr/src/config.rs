//! Environment configuration (prefix XTRACKR_). Parsed and validated once at startup.
//! Secret values never appear in errors or logs.
use std::net::SocketAddr;
#[cfg(feature = "insights")]
use std::path::PathBuf;
use std::str::FromStr;
use std::time::Duration;

use anyhow::{Context, Result, bail};

const PREFIX: &str = "XTRACKR_";

pub struct Config {
    pub database_url: String,
    pub addr: SocketAddr,
    /// HMAC key for identifiers; the OIDC flow-cookie key is derived from it.
    pub id_key: Vec<u8>,
    pub public: PublicUrl,
    pub signup_open: bool,
    pub session_days: u32,
    /// Set only when issuer and client id are configured.
    #[cfg(feature = "oidc")]
    pub oidc: Option<OidcConfig>,
    /// Secret the site's same-origin proxy sends with the client IP (insights).
    #[cfg(feature = "insights")]
    pub proxy_key: Option<String>,
    /// MaxMind-format city database for insights geo; None = no geo.
    #[cfg(feature = "insights")]
    pub geo_db: Option<PathBuf>,
    pub retention_days: u32,
    pub cookie_days: u32,
    pub cookie_domain: Option<String>,
    /// Default country code for phone numbers, digits only.
    pub phone_cc: Option<String>,
    pub pool: u32,
    pub queue: usize,
    pub batch: usize,
    pub flush: Duration,
}

/// XTRACKR_PUBLIC_URL split into the base URL (no trailing slash) and its origin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicUrl {
    /// e.g. https://xtrackr.example.com or https://example.com/xtrackr
    pub base: String,
    /// scheme://host[:port], lower-case; compared with the Origin header.
    pub origin: String,
}

impl PublicUrl {
    fn parse(raw: &str) -> Option<Self> {
        let base = raw.trim().trim_end_matches('/');
        let (scheme, rest) = base.split_once("://")?;
        let scheme = scheme.to_ascii_lowercase();
        let authority = rest.split('/').next()?;
        let valid = matches!(scheme.as_str(), "http" | "https")
            && !authority.is_empty()
            && !rest.contains(['?', '#'])
            && authority.bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'[' | b']')
            });
        valid.then(|| Self {
            base: base.to_owned(),
            origin: format!("{scheme}://{}", authority.to_ascii_lowercase()),
        })
    }
}

#[cfg(feature = "oidc")]
pub struct OidcConfig {
    pub issuer: String,
    pub client_id: String,
    pub client_secret: Option<String>,
    pub label: String,
}

/// XTRACKR_DATABASE_URL alone, for CLI commands.
pub fn database_url() -> Result<String> {
    var("DATABASE_URL").with_context(|| format!("{PREFIX}DATABASE_URL is required"))
}

/// XTRACKR_LOG_JSON, read before the rest so every subcommand logs the same way.
pub fn log_json() -> Result<bool> {
    let v = var("LOG_JSON");
    match v.as_deref() {
        None | Some("false" | "0") => Ok(false),
        Some("true" | "1") => Ok(true),
        Some(_) => bail!("{PREFIX}LOG_JSON must be true or false"),
    }
}

fn var(name: &str) -> Option<String> {
    let v = std::env::var(format!("{PREFIX}{name}")).ok()?;
    let v = v.trim();
    (!v.is_empty()).then(|| v.to_owned())
}

impl Config {
    pub fn from_env() -> Result<Self> {
        Self::from_lookup(var)
    }

    fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let req = |name: &str| get(name).with_context(|| format!("{PREFIX}{name} is required"));

        let public = PublicUrl::parse(&req("PUBLIC_URL")?)
            .with_context(|| format!("{PREFIX}PUBLIC_URL must be an http(s) URL"))?;
        let signup_open = match get("SIGNUP").as_deref() {
            None | Some("closed") => false,
            Some("open") => true,
            Some(_) => bail!("{PREFIX}SIGNUP must be open or closed"),
        };
        #[cfg(feature = "oidc")]
        let oidc = match (get("OIDC_ISSUER"), get("OIDC_CLIENT_ID")) {
            (Some(issuer), Some(client_id)) => Some(OidcConfig {
                issuer,
                client_id,
                client_secret: get("OIDC_CLIENT_SECRET"),
                label: get("OIDC_LABEL").unwrap_or_else(|| "Microapps ID".to_owned()),
            }),
            _ => None,
        };
        let id_key = req("ID_KEY")?.into_bytes();
        if id_key.len() < 32 {
            bail!("{PREFIX}ID_KEY must be at least 32 bytes");
        }
        let cookie_domain = get("COOKIE_DOMAIN");
        if cookie_domain.as_deref().is_some_and(|d| {
            !d.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        }) {
            bail!("{PREFIX}COOKIE_DOMAIN must be a host name");
        }
        let phone_cc = get("PHONE_CC").map(|cc| cc.trim_start_matches('+').to_owned());
        if phone_cc.as_deref().is_some_and(|cc| {
            cc.is_empty() || cc.len() > 3 || !cc.bytes().all(|b| b.is_ascii_digit())
        }) {
            bail!("{PREFIX}PHONE_CC must be 1 to 3 digits");
        }
        let config = Self {
            database_url: req("DATABASE_URL")?,
            addr: num(&get, "ADDR", SocketAddr::from(([127, 0, 0, 1], 8790)))?,
            id_key,
            public,
            signup_open,
            session_days: num(&get, "SESSION_DAYS", 30)?,
            #[cfg(feature = "oidc")]
            oidc,
            #[cfg(feature = "insights")]
            proxy_key: get("PROXY_KEY"),
            #[cfg(feature = "insights")]
            geo_db: get("GEO_DB").map(PathBuf::from),
            retention_days: num(&get, "RETENTION_DAYS", 395)?,
            cookie_days: num(&get, "COOKIE_DAYS", 400)?,
            cookie_domain,
            phone_cc,
            pool: num(&get, "POOL", 4)?,
            queue: num(&get, "QUEUE", 10_000)?,
            batch: num(&get, "BATCH", 500)?,
            flush: Duration::from_millis(num(&get, "FLUSH_MS", 200)?),
        };
        if config.retention_days == 0
            || config.pool == 0
            || config.queue == 0
            || config.batch == 0
            || config.flush.is_zero()
        {
            bail!("{PREFIX}RETENTION_DAYS, POOL, QUEUE, BATCH and FLUSH_MS must be positive");
        }
        // Browsers cap cookie lifetime at 400 days.
        if !(1..=400).contains(&config.cookie_days) {
            bail!("{PREFIX}COOKIE_DAYS must be 1 to 400");
        }
        if !(1..=400).contains(&config.session_days) {
            bail!("{PREFIX}SESSION_DAYS must be 1 to 400");
        }
        Ok(config)
    }
}

fn num<T: FromStr>(get: &impl Fn(&str) -> Option<String>, name: &str, default: T) -> Result<T> {
    match get(name) {
        None => Ok(default),
        Some(v) => v
            .parse()
            .ok()
            .with_context(|| format!("{PREFIX}{name} is not valid")),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    const KEY: &str = "0123456789abcdef0123456789abcdef";

    fn load(pairs: &[(&str, &str)]) -> Result<Config> {
        let mut env: HashMap<&str, &str> = [
            ("DATABASE_URL", "postgres://x"),
            ("PUBLIC_URL", "https://XT.example.com/"),
            ("ID_KEY", KEY),
        ]
        .into();
        env.extend(pairs.iter().copied());
        Config::from_lookup(|k| {
            env.get(k)
                .filter(|v| !v.is_empty())
                .map(|v| (*v).to_owned())
        })
    }

    #[test]
    fn defaults() {
        let c = load(&[]).unwrap();
        assert_eq!(c.addr.to_string(), "127.0.0.1:8790");
        assert_eq!(
            c.public,
            PublicUrl {
                base: "https://XT.example.com".into(),
                origin: "https://xt.example.com".into()
            }
        );
        assert!(!c.signup_open);
        assert_eq!(c.session_days, 30);
        #[cfg(feature = "oidc")]
        assert!(c.oidc.is_none());
        assert_eq!(
            (c.retention_days, c.cookie_days, c.pool, c.queue, c.batch),
            (395, 400, 4, 10_000, 500)
        );
        assert_eq!(c.flush, Duration::from_millis(200));
        assert!(c.cookie_domain.is_none() && c.phone_cc.is_none());
        #[cfg(feature = "insights")]
        assert!(c.proxy_key.is_none() && c.geo_db.is_none());
    }

    #[test]
    fn rejects_bad_values_without_echoing_secrets() {
        let short = "short-secret-key";
        let err = format!("{:#}", load(&[("ID_KEY", short)]).err().unwrap());
        assert!(err.contains("ID_KEY") && !err.contains(short));
        assert!(load(&[("PUBLIC_URL", "")]).is_err());
        assert!(load(&[("PUBLIC_URL", "xt.example.com")]).is_err());
        assert!(load(&[("PUBLIC_URL", "ftp://xt.example.com")]).is_err());
        assert!(load(&[("SIGNUP", "maybe")]).is_err());
        assert!(load(&[("SESSION_DAYS", "0")]).is_err());
        assert!(load(&[("POOL", "0")]).is_err());
        assert!(load(&[("QUEUE", "lots")]).is_err());
        assert!(load(&[("COOKIE_DAYS", "401")]).is_err());
        assert!(load(&[("COOKIE_DOMAIN", "a.com; HttpOnly")]).is_err());
        assert!(load(&[("PHONE_CC", "38a")]).is_err());
        assert_eq!(
            load(&[("PHONE_CC", "+380")]).unwrap().phone_cc.as_deref(),
            Some("380")
        );
    }

    #[test]
    fn public_url_with_path_and_port() {
        let c = load(&[
            ("PUBLIC_URL", "http://localhost:8790/xt/"),
            ("SIGNUP", "open"),
        ])
        .unwrap();
        assert_eq!(
            (c.public.base.as_str(), c.public.origin.as_str()),
            ("http://localhost:8790/xt", "http://localhost:8790")
        );
        assert!(c.signup_open);
    }

    #[cfg(feature = "oidc")]
    #[test]
    fn oidc_needs_issuer_and_client_id() {
        let only_issuer = load(&[("OIDC_ISSUER", "https://id.example.com")]).unwrap();
        assert!(only_issuer.oidc.is_none());
        let c = load(&[
            ("OIDC_ISSUER", "https://id.example.com"),
            ("OIDC_CLIENT_ID", "xt"),
        ])
        .unwrap();
        let o = c.oidc.unwrap();
        assert_eq!((o.label.as_str(), o.client_secret), ("Microapps ID", None));
    }
}
