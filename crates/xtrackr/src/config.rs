//! Environment configuration (prefix XTRACKR_). Parsed and validated once at startup.
//! Secret values never appear in errors or logs.
use std::net::SocketAddr;
use std::str::FromStr;
use std::time::Duration;

use anyhow::{Context, Result, bail};

const PREFIX: &str = "XTRACKR_";

pub struct Config {
    pub database_url: String,
    pub addr: SocketAddr,
    /// Allowed site hosts, lower-case.
    pub sites: Vec<String>,
    /// HMAC key for identifiers and the admin cookie.
    pub id_key: Vec<u8>,
    pub admin_token: String,
    /// None: the webhook route answers 404.
    pub webhook_token: Option<String>,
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

        let sites: Vec<String> = req("SITES")?
            .split(',')
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        if sites.is_empty() {
            bail!("{PREFIX}SITES must list at least one host");
        }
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
            sites,
            id_key,
            admin_token: req("ADMIN_TOKEN")?,
            webhook_token: get("WEBHOOK_TOKEN"),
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
            ("SITES", "Example.com, shop.example.com,"),
            ("ID_KEY", KEY),
            ("ADMIN_TOKEN", "secret-admin"),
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
        assert_eq!(c.sites, ["example.com", "shop.example.com"]);
        assert_eq!(
            (c.retention_days, c.cookie_days, c.pool, c.queue, c.batch),
            (395, 400, 4, 10_000, 500)
        );
        assert_eq!(c.flush, Duration::from_millis(200));
        assert!(c.webhook_token.is_none() && c.cookie_domain.is_none() && c.phone_cc.is_none());
    }

    #[test]
    fn rejects_bad_values_without_echoing_secrets() {
        let short = "short-secret-key";
        let err = format!("{:#}", load(&[("ID_KEY", short)]).err().unwrap());
        assert!(err.contains("ID_KEY") && !err.contains(short));
        assert!(load(&[("ADMIN_TOKEN", "")]).is_err());
        assert!(load(&[("SITES", " , ")]).is_err());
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
}
