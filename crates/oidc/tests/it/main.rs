use std::{collections::HashMap, sync::Arc};

use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::HeaderMap,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD as B64},
};
use oidc_login::{Config, Error, Flow, Provider};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::{net::TcpListener, sync::Mutex, task::JoinHandle};
use url::Url;

const NOW: i64 = 10_000;
const KEY: [u8; 32] = [42; 32];

#[derive(Default)]
struct Exchange {
    response: Option<Response>,
    request: Option<(HeaderMap, String)>,
}

struct Fake {
    config: Config,
    exchange: Arc<Mutex<Exchange>>,
    server: JoinHandle<()>,
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.server.abort();
    }
}

impl Fake {
    async fn start(change: impl FnOnce(&mut Value)) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let issuer = format!("http://{}", listener.local_addr().unwrap());
        let mut discovery = json!({
            "issuer": issuer,
            "authorization_endpoint": format!("{issuer}/authorize?existing=yes"),
            "token_endpoint": format!("{issuer}/token"),
        });
        change(&mut discovery);
        let exchange = Arc::new(Mutex::new(Exchange::default()));
        let app = Router::new()
            .route(
                "/.well-known/openid-configuration",
                get(move || async move { Json(discovery) }),
            )
            .route("/token", post(token))
            .with_state(exchange.clone());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let config = Config {
            issuer,
            client_id: "client".into(),
            client_secret: None,
            redirect_uri: "https://example.test/callback".into(),
            scopes: vec![],
        };
        Self {
            config,
            exchange,
            server,
        }
    }

    async fn provider(&self) -> Provider {
        Provider::discover(self.config.clone()).await.unwrap()
    }

    async fn mint(&self, flow: &Flow, change: impl FnOnce(&mut Value)) {
        let mut claims = json!({
            "iss": self.config.issuer, "sub": "person", "aud": "client", "exp": NOW + 60,
            "nonce": flow.nonce, "email": "person@example.test", "email_verified": true,
            "name": "Person", "preferred_username": "person",
        });
        change(&mut claims);
        let header = B64.encode(br#"{"alg":"none"}"#);
        let payload = B64.encode(serde_json::to_vec(&claims).unwrap());
        let response = Json(json!({"id_token": format!("{header}.{payload}.")}));
        self.exchange.lock().await.response = Some(response.into_response());
    }
}

async fn token(
    State(exchange): State<Arc<Mutex<Exchange>>>,
    headers: HeaderMap,
    body: String,
) -> Response {
    let mut exchange = exchange.lock().await;
    exchange.request = Some((headers, body));
    exchange.response.take().unwrap()
}

#[tokio::test]
async fn happy_path_and_pkce() {
    let fake = Fake::start(|_| {}).await;
    let provider = fake.provider().await;
    let (url, flow) = provider.begin(NOW);
    let url = Url::parse(&url).unwrap();
    assert_eq!(url.path(), "/authorize");
    let query: HashMap<_, _> = url.query_pairs().collect();
    for (key, value) in [
        ("existing", "yes"),
        ("response_type", "code"),
        ("client_id", "client"),
        ("redirect_uri", fake.config.redirect_uri.as_str()),
        ("scope", "openid email profile"),
        ("state", &flow.state),
        ("nonce", &flow.nonce),
        ("code_challenge_method", "S256"),
    ] {
        assert_eq!(query[key], value);
    }
    for value in [&flow.verifier, &flow.nonce, &flow.state] {
        assert_eq!(B64.decode(value).unwrap().len(), 32);
    }
    assert_ne!(flow.state, flow.nonce);
    assert_ne!(flow.nonce, flow.verifier);
    let flow = Flow::open(&flow.seal(&KEY), &KEY).unwrap();
    fake.mint(&flow, |_| {}).await;
    let claims = provider
        .finish(&flow, "code +", &flow.state, NOW)
        .await
        .unwrap();
    assert_eq!(claims.issuer, fake.config.issuer);
    assert_eq!(claims.subject, "person");
    assert_eq!(claims.email.as_deref(), Some("person@example.test"));
    assert!(claims.email_verified);
    assert_eq!(claims.name.as_deref(), Some("Person"));
    assert_eq!(claims.preferred_username.as_deref(), Some("person"));
    let (headers, body) = fake.exchange.lock().await.request.take().unwrap();
    assert!(!headers.contains_key("authorization"));
    assert_eq!(headers["content-type"], "application/x-www-form-urlencoded");
    let form: HashMap<_, _> = url::form_urlencoded::parse(body.as_bytes()).collect();
    assert_eq!(form["grant_type"], "authorization_code");
    assert_eq!(form["code"], "code +");
    assert_eq!(form["redirect_uri"], fake.config.redirect_uri);
    assert_eq!(form["client_id"], "client");
    assert_eq!(form["code_verifier"], flow.verifier);
    assert_eq!(
        query["code_challenge"],
        B64.encode(Sha256::digest(form["code_verifier"].as_bytes()))
    );
}

#[tokio::test]
async fn basic_auth_and_custom_scope() {
    let mut fake = Fake::start(|_| {}).await;
    fake.config.client_secret = Some("secret +:".into());
    fake.config.scopes = vec!["email".into()];
    let provider = fake.provider().await;
    let (url, flow) = provider.begin(NOW);
    assert!(
        Url::parse(&url)
            .unwrap()
            .query_pairs()
            .any(|(key, value)| key == "scope" && value == "openid email")
    );
    fake.mint(&flow, |claims| claims["email_verified"] = json!("true"))
        .await;
    assert!(
        provider
            .finish(&flow, "code", &flow.state, NOW)
            .await
            .unwrap()
            .email_verified
    );
    let (headers, body) = fake.exchange.lock().await.request.take().unwrap();
    let basic = headers["authorization"]
        .to_str()
        .unwrap()
        .strip_prefix("Basic ")
        .unwrap();
    assert_eq!(STANDARD.decode(basic).unwrap(), b"client:secret+%2B%3A");
    assert!(
        !url::form_urlencoded::parse(body.as_bytes()).any(|(key, _)| key.starts_with("client_"))
    );
}

#[tokio::test]
async fn rejects_invalid_discovery() {
    for (field, value) in [
        ("issuer", "https://other.example"),
        ("token_endpoint", "http://public.example"),
        ("authorization_endpoint", ""),
    ] {
        let fake = Fake::start(|doc| doc[field] = json!(value)).await;
        assert!(matches!(
            Provider::discover(fake.config.clone()).await,
            Err(Error::BadResponse)
        ));
    }
}

#[tokio::test]
async fn rejects_bad_state_and_expired_flow_before_exchange() {
    let fake = Fake::start(|_| {}).await;
    let provider = fake.provider().await;
    let (_, flow) = provider.begin(NOW);
    for (state, now) in [
        ("other", NOW),
        (&flow.state, NOW + 601),
        (&flow.state, NOW - 1),
    ] {
        assert!(matches!(
            provider.finish(&flow, "code", state, now).await,
            Err(Error::BadFlow)
        ));
    }
    assert!(fake.exchange.lock().await.request.is_none());
    fake.mint(&flow, |claims| claims["exp"] = json!(NOW + 601))
        .await;
    assert!(
        provider
            .finish(&flow, "code", &flow.state, NOW + 600)
            .await
            .is_ok()
    );
}

#[test]
fn rejects_tampered_flow_and_short_key() {
    let flow = Flow {
        state: "state".into(),
        nonce: "nonce".into(),
        verifier: "verifier".into(),
        started: NOW,
    };
    let value = flow.seal(&KEY);
    assert_eq!(Flow::open(&value, &KEY).unwrap(), flow);
    let mut bytes = B64.decode(&value).unwrap();
    bytes[2] ^= 1;
    assert!(matches!(
        Flow::open(&B64.encode(bytes), &KEY),
        Err(Error::BadFlow)
    ));
    assert!(matches!(
        Flow::open(&value, &KEY[..31]),
        Err(Error::BadFlow)
    ));
    assert!(flow.seal(&KEY[..31]).is_empty());
}

#[tokio::test]
async fn validates_id_token_claims() {
    let fake = Fake::start(|_| {}).await;
    let provider = fake.provider().await;
    let (_, flow) = provider.begin(NOW);
    for (field, value, reason) in [
        ("iss", json!("https://other.example"), "issuer mismatch"),
        ("aud", json!("other"), "audience mismatch"),
        ("exp", json!(NOW - 60), "expired"),
        ("nonce", json!("wrong"), "nonce mismatch"),
        (
            "aud",
            json!(["client", "other"]),
            "authorized party mismatch",
        ),
    ] {
        fake.mint(&flow, |claims| claims[field] = value).await;
        assert!(
            matches!(provider.finish(&flow, "code", &flow.state, NOW).await, Err(Error::BadToken(actual)) if actual == reason)
        );
    }
    for (azp, expected) in [("wrong", false), ("client", true)] {
        fake.mint(&flow, |claims| {
            claims["aud"] = json!(["client", "other"]);
            claims["azp"] = json!(azp);
            claims["exp"] = json!(NOW - 59);
        })
        .await;
        assert_eq!(
            provider
                .finish(&flow, "code", &flow.state, NOW)
                .await
                .is_ok(),
            expected
        );
    }
}

#[tokio::test]
async fn rejects_oversize_responses_with_or_without_length() {
    use std::{convert::Infallible, task::Poll};
    let fake = Fake::start(|_| {}).await;
    let provider = fake.provider().await;
    let (_, flow) = provider.begin(NOW);
    fake.mint(&flow, |_| {}).await;
    let body = fake
        .exchange
        .lock()
        .await
        .response
        .take()
        .unwrap()
        .into_body();
    let token = axum::body::to_bytes(body, 4096).await.unwrap();
    let padding = vec![b' '; 1024 * 1024];
    let oversized = [padding.as_slice(), token.as_ref()].concat();
    let mut chunks = [Ok::<_, Infallible>(padding), Ok(token.to_vec())].into_iter();
    struct Stream<F>(F);
    impl<T, F: FnMut() -> Option<T> + Unpin> futures_core::Stream for Stream<F> {
        type Item = T;
        fn poll_next(
            mut self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
        ) -> Poll<Option<T>> {
            Poll::Ready((self.0)())
        }
    }
    let stream = Body::from_stream(Stream(move || chunks.next()));
    for body in [Body::from(oversized), stream] {
        fake.exchange.lock().await.response = Some(body.into_response());
        assert!(matches!(
            provider.finish(&flow, "code", &flow.state, NOW).await,
            Err(Error::BadResponse)
        ));
    }
}
