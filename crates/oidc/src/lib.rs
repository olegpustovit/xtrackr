//! Minimal OpenID Connect sign-in for a server-side web app: discovery, authorization code flow
//! with S256 PKCE, state and nonce, code exchange at the token endpoint, and ID token claim checks
//! (iss, aud, exp, nonce). The ID token comes straight from the token endpoint over TLS, which
//! OpenID Connect Core 3.1.3.7 accepts in place of a signature check. Knows nothing about the app:
//! the app maps `Claims` to its own users and sessions.

/// Provider settings.
#[derive(Clone)]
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
#[derive(Clone, PartialEq, Eq)]
pub struct Flow {
    pub state: String,
    pub nonce: String,
    pub verifier: String,
    /// Unix seconds when the flow started; `finish` rejects flows older than 10 minutes.
    pub started: i64,
}

use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use hmac::{Hmac, Mac};
use serde::{Deserialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use url::{Url, form_urlencoded};

type FlowMac = Hmac<Sha256>;
const MAX_RESPONSE: usize = 1024 * 1024;

impl Flow {
    /// Sign a URL-safe cookie value with HMAC-SHA256. An empty value signals failure,
    /// including when the key is shorter than 32 bytes.
    pub fn seal(&self, key: &[u8]) -> String {
        let Ok(mut mac) = flow_mac(key) else {
            return String::new();
        };
        let Ok(mut bytes) =
            serde_json::to_vec(&(&self.state, &self.nonce, &self.verifier, self.started))
        else {
            return String::new();
        };
        mac.update(&bytes);
        bytes.extend_from_slice(&mac.finalize().into_bytes());
        B64.encode(bytes)
    }

    /// Verify the signature and parse. Error::BadFlow when tampered or malformed.
    pub fn open(value: &str, key: &[u8]) -> Result<Self, Error> {
        let mut mac = flow_mac(key)?;
        let bytes = B64.decode(value).map_err(|_| Error::BadFlow)?;
        let tag_start = bytes.len().checked_sub(32).ok_or(Error::BadFlow)?;
        let (payload, tag) = bytes.split_at(tag_start);
        mac.update(payload);
        mac.verify_slice(tag).map_err(|_| Error::BadFlow)?;
        let (state, nonce, verifier, started) =
            serde_json::from_slice(payload).map_err(|_| Error::BadFlow)?;
        Ok(Self {
            state,
            nonce,
            verifier,
            started,
        })
    }
}

fn flow_mac(key: &[u8]) -> Result<FlowMac, Error> {
    if key.len() < 32 {
        return Err(Error::BadFlow);
    }
    FlowMac::new_from_slice(key).map_err(|_| Error::BadFlow)
}

/// A discovered provider. Cheap to clone.
#[derive(Clone)]
pub struct Provider {
    config: Config,
    http: reqwest::Client,
    authorization_endpoint: Url,
    token_endpoint: Url,
}

#[derive(Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
}

#[derive(Deserialize)]
struct TokenResponse {
    id_token: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Audience {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum EmailVerified {
    Bool(bool),
    Text(String),
}

#[derive(Deserialize)]
struct IdToken {
    iss: String,
    sub: String,
    aud: Audience,
    azp: Option<String>,
    exp: i64,
    nonce: String,
    email: Option<String>,
    email_verified: Option<EmailVerified>,
    name: Option<String>,
    preferred_username: Option<String>,
}

impl Provider {
    /// Fetch {issuer}/.well-known/openid-configuration and check its issuer matches exactly.
    /// HTTP calls have a 10 s timeout, follow no redirects and read at most 1 MiB.
    pub async fn discover(config: Config) -> Result<Self, Error> {
        let mut issuer = provider_url(&config.issuer).ok_or(Error::Config("invalid issuer URL"))?;
        if issuer.query().is_some() {
            return Err(Error::Config("invalid issuer URL"));
        }
        issuer
            .path_segments_mut()
            .map_err(|_| Error::Config("invalid issuer URL"))?
            .pop_if_empty()
            .extend([".well-known", "openid-configuration"]);
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .map_err(|_| Error::Http)?;
        let metadata: Discovery = read_json(http.get(issuer)).await?;
        if metadata.issuer != config.issuer {
            return Err(Error::BadResponse);
        }
        let authorization_endpoint =
            provider_url(&metadata.authorization_endpoint).ok_or(Error::BadResponse)?;
        let token_endpoint = provider_url(&metadata.token_endpoint).ok_or(Error::BadResponse)?;
        Ok(Self {
            config,
            http,
            authorization_endpoint,
            token_endpoint,
        })
    }

    /// Return the redirect URL and flow to store. An empty URL signals RNG failure.
    pub fn begin(&self, now: i64) -> (String, Flow) {
        let mut random = [[0_u8; 32]; 3];
        if getrandom::fill(random.as_flattened_mut()).is_err() {
            return (
                String::new(),
                Flow {
                    state: String::new(),
                    nonce: String::new(),
                    verifier: String::new(),
                    started: now,
                },
            );
        }
        let [state, nonce, verifier] = random.map(|bytes| B64.encode(bytes));
        let flow = Flow {
            state,
            nonce,
            verifier,
            started: now,
        };
        let challenge = B64.encode(Sha256::digest(flow.verifier.as_bytes()));
        let scope = if self.config.scopes.is_empty() {
            "openid email profile".to_owned()
        } else {
            format!("openid {}", self.config.scopes.join(" "))
        };
        let mut url = self.authorization_endpoint.clone();
        url.query_pairs_mut().extend_pairs([
            ("response_type", "code"),
            ("client_id", &self.config.client_id),
            ("redirect_uri", &self.config.redirect_uri),
            ("scope", &scope),
            ("state", &flow.state),
            ("nonce", &flow.nonce),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ]);
        (url.into(), flow)
    }

    /// Check the state and flow age, exchange the code, and validate the ID token.
    pub async fn finish(
        &self,
        flow: &Flow,
        code: &str,
        state: &str,
        now: i64,
    ) -> Result<Claims, Error> {
        if !(0..=600).contains(&now.saturating_sub(flow.started))
            || flow.state.is_empty()
            || flow.nonce.is_empty()
            || flow.verifier.is_empty()
            || !secret_eq(state, &flow.state)
        {
            return Err(Error::BadFlow);
        }
        let body = {
            let mut form = form_urlencoded::Serializer::new(String::new());
            form.extend_pairs([
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", &self.config.redirect_uri),
                ("code_verifier", &flow.verifier),
            ]);
            if self.config.client_secret.is_none() {
                form.append_pair("client_id", &self.config.client_id);
            }
            form.finish()
        };
        let mut request = self
            .http
            .post(self.token_endpoint.clone())
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .body(body);
        if let Some(secret) = &self.config.client_secret {
            let encode =
                |value: &str| form_urlencoded::byte_serialize(value.as_bytes()).collect::<String>();
            request = request.basic_auth(encode(&self.config.client_id), Some(encode(secret)));
        }
        let response: TokenResponse = read_json(request).await?;
        let mut segments = response.id_token.split('.');
        let token = match (
            segments.next(),
            segments.next(),
            segments.next(),
            segments.next(),
        ) {
            (Some(header), Some(payload), Some(_), None) if !header.is_empty() => B64
                .decode(payload)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<IdToken>(&bytes).ok()),
            _ => None,
        }
        .ok_or(Error::BadToken("malformed token"))?;
        if token.iss != self.config.issuer {
            return Err(Error::BadToken("issuer mismatch"));
        }
        let audiences = match &token.aud {
            Audience::One(audience) => std::slice::from_ref(audience),
            Audience::Many(audiences) => audiences.as_slice(),
        };
        if !audiences.contains(&self.config.client_id) {
            return Err(Error::BadToken("audience mismatch"));
        }
        if (audiences.len() > 1 || token.azp.is_some())
            && token.azp.as_ref() != Some(&self.config.client_id)
        {
            return Err(Error::BadToken("authorized party mismatch"));
        }
        if token.exp <= now.saturating_sub(60) {
            return Err(Error::BadToken("expired"));
        }
        if !secret_eq(&token.nonce, &flow.nonce) {
            return Err(Error::BadToken("nonce mismatch"));
        }
        if token.sub.is_empty() {
            return Err(Error::BadToken("missing subject"));
        }
        Ok(Claims {
            issuer: token.iss,
            subject: token.sub,
            email: token.email,
            email_verified: match token.email_verified {
                Some(EmailVerified::Bool(value)) => value,
                Some(EmailVerified::Text(value)) => value == "true",
                None => false,
            },
            name: token.name,
            preferred_username: token.preferred_username,
        })
    }
}

fn secret_eq(left: &str, right: &str) -> bool {
    left.as_bytes().ct_eq(right.as_bytes()).into()
}

fn provider_url(value: &str) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    if url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    (url.scheme() == "https"
        || (url.scheme() == "http"
            && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))))
    .then_some(url)
}

async fn read_json<T: DeserializeOwned>(request: reqwest::RequestBuilder) -> Result<T, Error> {
    let mut response = request.send().await.map_err(|_| Error::Http)?;
    if !response.status().is_success() {
        return Err(Error::Http);
    }
    if response
        .content_length()
        .is_some_and(|len| len > MAX_RESPONSE as u64)
    {
        return Err(Error::BadResponse);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| Error::Http)? {
        if chunk.len() > MAX_RESPONSE - bytes.len() {
            return Err(Error::BadResponse);
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| Error::BadResponse)
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config").finish_non_exhaustive()
    }
}

impl std::fmt::Debug for Flow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Flow")
            .field("started", &self.started)
            .finish_non_exhaustive()
    }
}
