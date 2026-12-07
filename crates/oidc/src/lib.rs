//! Minimal OpenID Connect sign-in for a server-side web app: discovery, authorization code flow
//! with S256 PKCE, state and nonce, code exchange at the token endpoint, and ID token claim checks
//! (iss, aud, exp, nonce). The ID token comes straight from the token endpoint over TLS, which
//! OpenID Connect Core 3.1.3.7 accepts in place of a signature check. Knows nothing about the app:
//! the app maps `Claims` to its own users and sessions.

/// Provider settings.
#[derive(Debug, Clone)]
pub struct Config {
    /// Issuer URL, e.g. https://id.microapps.space. HTTPS, or http only for loopback (tests, development).
    pub issuer: String,
    pub client_id: String,
    /// Confidential clients send it with HTTP Basic at the token endpoint.
    pub client_secret: Option<String>,
    /// Exact registered callback URL.
    pub redirect_uri: String,
    /// Scopes in addition to "openid". Default: ["email", "profile"].
    pub scopes: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("provider request failed")]
    Http,
    #[error("provider returned an invalid response")]
    BadResponse,
    #[error("invalid configuration: {0}")]
    Config(&'static str),
    #[error("sign-in flow is invalid or expired")]
    BadFlow,
    #[error("ID token rejected: {0}")]
    BadToken(&'static str),
}

/// What the app learns about the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claims {
    pub issuer: String,
    pub subject: String,
    pub email: Option<String>,
    pub email_verified: bool,
    pub name: Option<String>,
    pub preferred_username: Option<String>,
}

/// Pending sign-in state the app keeps in a short-lived HttpOnly cookie between `begin` and `finish`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flow {
    pub state: String,
    pub nonce: String,
    pub verifier: String,
    /// Unix seconds when the flow started; `finish` rejects flows older than 10 minutes.
    pub started: i64,
}

impl Flow {
    /// Serialise and sign with HMAC-SHA256 under `key` (>= 32 bytes) for a cookie value (URL-safe).
    pub fn seal(&self, key: &[u8]) -> String {
        todo!("{key:?}")
    }
    /// Verify the signature and parse. Error::BadFlow when tampered or malformed.
    pub fn open(value: &str, key: &[u8]) -> Result<Self, Error> {
        todo!("{value} {key:?}")
    }
}

/// A discovered provider. Cheap to clone.
#[derive(Clone)]
pub struct Provider {
    config: Config,
}

impl Provider {
    /// Fetch {issuer}/.well-known/openid-configuration and check its issuer matches exactly.
    /// HTTP calls have a 10 s timeout, follow no redirects and read at most 1 MiB.
    pub async fn discover(config: Config) -> Result<Self, Error> {
        todo!("{config:?}")
    }
    /// The URL to redirect the browser to, and the flow to store. `now` is unix seconds.
    pub fn begin(&self, now: i64) -> (String, Flow) {
        todo!("{now} {:?}", self.config)
    }
    /// Check `state` against the flow, exchange `code` (with the PKCE verifier) and validate the ID token.
    pub async fn finish(&self, flow: &Flow, code: &str, state: &str, now: i64) -> Result<Claims, Error> {
        todo!("{flow:?} {code} {state} {now}")
    }
}
