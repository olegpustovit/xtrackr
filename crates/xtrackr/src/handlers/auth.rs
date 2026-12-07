//! Cookies, the admin session and the webhook bearer token.
//! Secrets are reduced to keyed digests at startup; requests compare digests in constant time.
use axum::http::header::{AUTHORIZATION, COOKIE};
use axum::http::{HeaderMap, HeaderValue};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use subtle::ConstantTimeEq;
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;

pub const ID_COOKIE: &str = "xt_id";
pub const ADMIN_COOKIE: &str = "xt_admin";
pub const ADMIN_LOGOUT: &str = "xt_admin=; Max-Age=0; Path=/; HttpOnly; Secure; SameSite=Strict";

#[derive(Clone)]
pub struct Keys {
    mac: HmacSha256,
    /// hex(HMAC(ID_KEY, "admin:" + ADMIN_TOKEN)), the admin cookie value.
    admin: [u8; 64],
    webhook: Option<[u8; 32]>,
}

impl Keys {
    pub fn new(
        id_key: &[u8],
        admin_token: &str,
        webhook_token: Option<&str>,
    ) -> anyhow::Result<Self> {
        let mac =
            HmacSha256::new_from_slice(id_key).map_err(|_| anyhow::anyhow!("invalid ID key"))?;
        let mut keys = Self {
            mac,
            admin: [0; 64],
            webhook: None,
        };
        keys.admin = keys.admin_value(admin_token);
        keys.webhook = webhook_token.map(|t| keys.digest(b"webhook:", t));
        Ok(keys)
    }

    fn digest(&self, label: &[u8], value: &str) -> [u8; 32] {
        let mut m = self.mac.clone();
        m.update(label);
        m.update(value.as_bytes());
        m.finalize().into_bytes().into()
    }

    fn admin_value(&self, token: &str) -> [u8; 64] {
        hex(&self.digest(b"admin:", token))
    }

    /// Set-Cookie value for a successful login, or None when the token is wrong.
    pub fn login(&self, token: &str) -> Option<HeaderValue> {
        let candidate = self.admin_value(token);
        if !bool::from(candidate.ct_eq(&self.admin)) {
            return None;
        }
        let mut v = Vec::with_capacity(128);
        v.extend_from_slice(b"xt_admin=");
        v.extend_from_slice(&candidate);
        v.extend_from_slice(b"; Path=/; HttpOnly; Secure; SameSite=Strict");
        HeaderValue::from_bytes(&v).ok()
    }

    pub fn is_admin(&self, headers: &HeaderMap) -> bool {
        cookie(headers, ADMIN_COOKIE).is_some_and(|v| v.as_bytes().ct_eq(&self.admin[..]).into())
    }

    pub fn webhook_enabled(&self) -> bool {
        self.webhook.is_some()
    }

    pub fn webhook_ok(&self, headers: &HeaderMap) -> bool {
        let Some(expected) = &self.webhook else {
            return false;
        };
        let token = headers
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "));
        token.is_some_and(|t| self.digest(b"webhook:", t.trim()).ct_eq(expected).into())
    }
}

fn hex(bytes: &[u8; 32]) -> [u8; 64] {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = [0; 64];
    for (i, b) in bytes.iter().enumerate() {
        out[2 * i] = DIGITS[usize::from(b >> 4)];
        out[2 * i + 1] = DIGITS[usize::from(b & 15)];
    }
    out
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
    use hmac::Mac;

    use super::*;

    const KEY: &[u8] = b"0123456789abcdef0123456789abcdef";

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

    fn expected_admin(token: &str) -> String {
        let mut m = HmacSha256::new_from_slice(KEY).unwrap();
        m.update(format!("admin:{token}").as_bytes());
        m.finalize()
            .into_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    #[test]
    fn admin_cookie_is_keyed_hmac_of_token() {
        let keys = Keys::new(KEY, "tok", None).unwrap();
        let set = keys.login("tok").unwrap();
        let want = expected_admin("tok");
        assert_eq!(
            set.to_str().unwrap(),
            format!("xt_admin={want}; Path=/; HttpOnly; Secure; SameSite=Strict")
        );
        assert!(keys.login("tok2").is_none());
        assert!(keys.login("").is_none());
        assert!(keys.is_admin(&headers(&[("cookie", &format!("a=1; xt_admin={want}"))])));
        assert!(!keys.is_admin(&headers(&[("cookie", "xt_admin=00")])));
        assert!(!keys.is_admin(&headers(&[(
            "cookie",
            &format!("xt_admin={}", expected_admin("other"))
        )])));
        assert!(!keys.is_admin(&HeaderMap::new()));
    }

    #[test]
    fn webhook_bearer() {
        let off = Keys::new(KEY, "a", None).unwrap();
        assert!(!off.webhook_enabled());
        assert!(!off.webhook_ok(&headers(&[("authorization", "Bearer ")])));
        let on = Keys::new(KEY, "a", Some("hook")).unwrap();
        assert!(on.webhook_ok(&headers(&[("authorization", "Bearer hook")])));
        assert!(!on.webhook_ok(&headers(&[("authorization", "Bearer hook2")])));
        assert!(!on.webhook_ok(&headers(&[("authorization", "hook")])));
        assert!(!on.webhook_ok(&HeaderMap::new()));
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
