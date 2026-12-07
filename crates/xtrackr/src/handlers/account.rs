//! Account API: config, sign-up, sign-in, the signed-in user, workspaces, sites, members, webhook tokens.
use axum::Json;
use axum::body::Bytes;
use axum::extract::{FromRequestParts, Path, State};
use axum::http::header::{CACHE_CONTROL, SET_COOKIE};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;
use xtrackr_core::components::account::{Role, User, Workspace};

use super::auth::{SESSION_COOKIE, SignedIn, cookie, session_clear, session_cookie};
use super::{ApiError, AppState, parse, text};

const WORKSPACE_MAX: usize = 64;

/// JSON with Cache-Control: no-store.
fn json(status: StatusCode, body: impl Serialize) -> Response {
    (status, [(CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

/// A path parameter; unparsable values are 404.
pub struct Param<T>(pub T);

impl<T: DeserializeOwned + Send> FromRequestParts<AppState> for Param<T> {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &AppState) -> Result<Self, ApiError> {
        Path::<T>::from_request_parts(parts, app)
            .await
            .map(|Path(v)| Param(v))
            .map_err(|_| ApiError::NotFound)
    }
}

pub fn workspace_name(raw: &str) -> Result<String, ApiError> {
    text(raw, WORKSPACE_MAX).ok_or(ApiError::BadRequest("workspace name is required"))
}

/// Start a session and return its Set-Cookie value.
pub async fn new_session(
    app: &AppState,
    user_id: i64,
    now: DateTime<Utc>,
) -> Result<HeaderValue, ApiError> {
    let token = app
        .accounts
        .create_session(user_id, now, app.session_days.into())
        .await?;
    session_cookie(&token, app.session_days).map_err(|e| ApiError::internal("session cookie", e))
}

async fn signed_in(app: &AppState, user: &User, now: DateTime<Utc>) -> Result<Response, ApiError> {
    let cookie = new_session(app, user.id, now).await?;
    Ok((StatusCode::NO_CONTENT, [(SET_COOKIE, cookie)]).into_response())
}

pub async fn config(State(app): State<AppState>) -> Response {
    let oidc = app
        .oidc_label()
        .map(|label| json!({ "label": label, "start": "/auth/oidc/start" }));
    json(
        StatusCode::OK,
        json!({ "signup": app.signup_open, "oidc": oidc }),
    )
}

#[derive(Deserialize)]
struct SignUp {
    username: String,
    password: String,
    workspace: String,
}

pub async fn signup(State(app): State<AppState>, body: Bytes) -> Result<Response, ApiError> {
    if !app.signup_open {
        return Err(ApiError::Forbidden("signup is closed"));
    }
    let b: SignUp = parse(&body)?;
    let workspace = workspace_name(&b.workspace)?;
    let now = Utc::now();
    let user = app
        .accounts
        .sign_up(&b.username, &b.password, &workspace, now)
        .await?;
    signed_in(&app, &user, now).await
}

#[derive(Deserialize)]
struct Login {
    username: String,
    password: String,
}

pub async fn login(State(app): State<AppState>, body: Bytes) -> Result<Response, ApiError> {
    let b: Login = parse(&body)?;
    let user = app
        .accounts
        .verify_password(&b.username, &b.password)
        .await?;
    signed_in(&app, &user, Utc::now()).await
}

pub async fn logout(State(app): State<AppState>, headers: HeaderMap) -> Result<Response, ApiError> {
    if let Some(token) = cookie(&headers, SESSION_COOKIE).filter(|t| !t.is_empty()) {
        app.accounts.end_session(token).await?;
    }
    Ok((StatusCode::NO_CONTENT, [(SET_COOKIE, session_clear())]).into_response())
}

#[derive(Serialize)]
struct Me {
    user: User,
    oidc_linked: bool,
    workspaces: Vec<Workspace>,
}

pub async fn me(
    State(app): State<AppState>,
    SignedIn(user): SignedIn,
) -> Result<Response, ApiError> {
    let oidc_linked = match app.oidc_issuer() {
        Some(issuer) => app.accounts.has_identity(user.id, issuer).await?,
        None => false,
    };
    let workspaces = app.accounts.workspaces(user.id).await?;
    Ok(json(
        StatusCode::OK,
        Me {
            user,
            oidc_linked,
            workspaces,
        },
    ))
}

#[derive(Deserialize)]
struct Password {
    current: Option<String>,
    new: String,
}

pub async fn password(
    State(app): State<AppState>,
    SignedIn(user): SignedIn,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    let b: Password = parse(&body)?;
    app.accounts
        .set_password(user.id, b.current.as_deref(), &b.new)
        .await
        .map_err(|e| match e {
            // 401 would read as "signed out" in the dashboard.
            xtrackr_core::components::account::AccountError::BadCredentials => {
                ApiError::Forbidden("Wrong current password")
            }
            e => e.into(),
        })?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn unlink_oidc(
    State(app): State<AppState>,
    SignedIn(user): SignedIn,
) -> Result<StatusCode, ApiError> {
    let issuer = app.oidc_issuer().ok_or(ApiError::NotFound)?;
    app.accounts.unlink_identity(user.id, issuer).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct NewWorkspace {
    name: String,
}

pub async fn create_workspace(
    State(app): State<AppState>,
    SignedIn(user): SignedIn,
    body: Bytes,
) -> Result<Response, ApiError> {
    let b: NewWorkspace = parse(&body)?;
    let name = workspace_name(&b.name)?;
    let ws = app
        .accounts
        .create_workspace(user.id, &name, Utc::now())
        .await?;
    Ok(json(StatusCode::CREATED, ws))
}

#[derive(Deserialize)]
struct NewSite {
    host: String,
}

pub async fn add_site(
    State(app): State<AppState>,
    SignedIn(user): SignedIn,
    Param(tenant): Param<i64>,
    body: Bytes,
) -> Result<Response, ApiError> {
    let b: NewSite = parse(&body)?;
    let host = app
        .accounts
        .add_site(user.id, tenant, &b.host, Utc::now())
        .await?;
    reload_sites(&app).await;
    Ok(json(StatusCode::CREATED, json!({ "host": host })))
}

pub async fn remove_site(
    State(app): State<AppState>,
    SignedIn(user): SignedIn,
    Param((tenant, host)): Param<(i64, String)>,
) -> Result<StatusCode, ApiError> {
    app.accounts.remove_site(user.id, tenant, &host).await?;
    reload_sites(&app).await;
    Ok(StatusCode::NO_CONTENT)
}

/// The change is stored either way; a failed reload is logged and caught up by the next one.
async fn reload_sites(app: &AppState) {
    if let Err(e) = app.sites.reload(&app.pool).await {
        tracing::error!(error = %e, "reload site directory failed");
    }
}

pub async fn members(
    State(app): State<AppState>,
    SignedIn(user): SignedIn,
    Param(tenant): Param<i64>,
) -> Result<Response, ApiError> {
    let members = app.accounts.members(user.id, tenant).await?;
    Ok(json(StatusCode::OK, members))
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum RoleIn {
    Owner,
    Member,
}

#[derive(Deserialize)]
struct NewMember {
    username: String,
    role: RoleIn,
}

pub async fn add_member(
    State(app): State<AppState>,
    SignedIn(user): SignedIn,
    Param(tenant): Param<i64>,
    body: Bytes,
) -> Result<Response, ApiError> {
    let b: NewMember = parse(&body)?;
    let role = match b.role {
        RoleIn::Owner => Role::Owner,
        RoleIn::Member => Role::Member,
    };
    let member = app
        .accounts
        .add_member(user.id, tenant, &b.username, role, Utc::now())
        .await?;
    Ok(json(StatusCode::CREATED, member))
}

pub async fn remove_member(
    State(app): State<AppState>,
    SignedIn(user): SignedIn,
    Param((tenant, member)): Param<(i64, i64)>,
) -> Result<StatusCode, ApiError> {
    app.accounts.remove_member(user.id, tenant, member).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn rotate_webhook(
    State(app): State<AppState>,
    SignedIn(user): SignedIn,
    Param(tenant): Param<i64>,
) -> Result<Response, ApiError> {
    let token = app.accounts.rotate_webhook_token(user.id, tenant).await?;
    Ok(json(StatusCode::OK, json!({ "token": token })))
}
