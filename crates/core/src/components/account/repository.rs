use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::PgPool;

#[derive(Debug, thiserror::Error)]
pub enum AccountError {
    #[error("invalid username")]
    InvalidUsername,
    #[error("password must be 10 to 256 characters")]
    WeakPassword,
    #[error("invalid site host")]
    InvalidHost,
    #[error("already exists")]
    Conflict,
    #[error("not found")]
    NotFound,
    #[error("not allowed")]
    Forbidden,
    #[error("wrong username or password")]
    BadCredentials,
    #[error("password hashing failed")]
    Hash,
    #[error("database: {0}")]
    Db(#[from] sqlx::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Owner,
    Member,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct User {
    pub id: i64,
    pub username: String,
    /// False for users created by OIDC sign-in without a password.
    pub has_password: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Workspace {
    pub id: i64,
    pub name: String,
    pub role: Role,
    /// Site hosts, sorted.
    pub sites: Vec<String>,
    pub webhook: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Member {
    pub user_id: i64,
    pub username: String,
    pub role: Role,
}

/// Lower-case; 3 to 32 of [a-z0-9._-]; must start with a letter or digit.
pub fn normalize_username(raw: &str) -> Result<String, AccountError> {
    todo!("{raw}")
}

/// Lower-case host without scheme, port, path or trailing dot; letters, digits, '-' and '.'; at least one dot or "localhost".
pub fn normalize_host(raw: &str) -> Result<String, AccountError> {
    todo!("{raw}")
}

/// A new random 32-byte token, base64url without padding, and its SHA-256.
pub fn new_token() -> (String, [u8; 32]) {
    todo!()
}

/// SHA-256 of a presented token.
pub fn token_hash(token: &str) -> [u8; 32] {
    todo!("{token}")
}

#[derive(Clone)]
pub struct Accounts {
    pool: PgPool,
}

impl Accounts {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Create a user with a password (argon2id, run on spawn_blocking) and a workspace they own, in one transaction.
    pub async fn sign_up(&self, username: &str, password: &str, workspace: &str, now: DateTime<Utc>) -> Result<User, AccountError> {
        todo!("{username} {} {workspace} {now} {:?}", password.len(), self.pool)
    }
    /// Create a user without a password (OIDC sign-up) and a workspace they own. Picks a free username
    /// from `preferred` (adding -2, -3, ... when taken), then links (issuer, subject).
    pub async fn sign_up_external(&self, preferred: &str, issuer: &str, subject: &str, workspace: &str, now: DateTime<Utc>) -> Result<User, AccountError> {
        todo!("{preferred} {issuer} {subject} {workspace} {now}")
    }
    /// Check a password. Unknown users and users without a password take the same time (verify against a dummy hash).
    pub async fn verify_password(&self, username: &str, password: &str) -> Result<User, AccountError> {
        todo!("{username} {}", password.len())
    }
    pub async fn set_password(&self, user_id: i64, current: Option<&str>, new: &str) -> Result<(), AccountError> {
        todo!("{user_id} {:?} {}", current.map(str::len), new.len())
    }

    /// Start a session; returns the token for the cookie.
    pub async fn create_session(&self, user_id: i64, now: DateTime<Utc>, days: i64) -> Result<String, AccountError> {
        todo!("{user_id} {now} {days}")
    }
    /// The user of a live session, or None.
    pub async fn session_user(&self, token: &str, now: DateTime<Utc>) -> Result<Option<User>, AccountError> {
        todo!("{token} {now}")
    }
    pub async fn end_session(&self, token: &str) -> Result<(), AccountError> {
        todo!("{token}")
    }
    /// Delete expired sessions; returns rows deleted.
    pub async fn purge_sessions(&self, now: DateTime<Utc>) -> Result<u64, AccountError> {
        todo!("{now}")
    }

    /// External identity -> user.
    pub async fn user_by_identity(&self, issuer: &str, subject: &str) -> Result<Option<User>, AccountError> {
        todo!("{issuer} {subject}")
    }
    /// Link; Conflict if the subject is linked to another user or the user already has a link for this issuer.
    pub async fn link_identity(&self, user_id: i64, issuer: &str, subject: &str, now: DateTime<Utc>) -> Result<(), AccountError> {
        todo!("{user_id} {issuer} {subject} {now}")
    }
    /// Refuse (Forbidden) when the user has no password, so they cannot lock themselves out.
    pub async fn unlink_identity(&self, user_id: i64, issuer: &str) -> Result<(), AccountError> {
        todo!("{user_id} {issuer}")
    }
    pub async fn has_identity(&self, user_id: i64, issuer: &str) -> Result<bool, AccountError> {
        todo!("{user_id} {issuer}")
    }

    /// Workspaces the user belongs to, with role and sites, ordered by id.
    pub async fn workspaces(&self, user_id: i64) -> Result<Vec<Workspace>, AccountError> {
        todo!("{user_id}")
    }
    /// Create a workspace owned by the user.
    pub async fn create_workspace(&self, user_id: i64, name: &str, now: DateTime<Utc>) -> Result<Workspace, AccountError> {
        todo!("{user_id} {name} {now}")
    }
    /// The user's role in a workspace; None when not a member.
    pub async fn role(&self, user_id: i64, tenant_id: i64) -> Result<Option<Role>, AccountError> {
        todo!("{user_id} {tenant_id}")
    }
    /// Tenant owning a site host, if the user is a member of it (for report access checks).
    pub async fn site_tenant_for_user(&self, user_id: i64, host: &str) -> Result<Option<i64>, AccountError> {
        todo!("{user_id} {host}")
    }

    /// Owner only. Conflict when the host belongs to any workspace.
    pub async fn add_site(&self, actor: i64, tenant_id: i64, host: &str, now: DateTime<Utc>) -> Result<String, AccountError> {
        todo!("{actor} {tenant_id} {host} {now}")
    }
    /// Owner only. Stops collection for the host; stored events stay.
    pub async fn remove_site(&self, actor: i64, tenant_id: i64, host: &str) -> Result<(), AccountError> {
        todo!("{actor} {tenant_id} {host}")
    }

    pub async fn members(&self, actor: i64, tenant_id: i64) -> Result<Vec<Member>, AccountError> {
        todo!("{actor} {tenant_id}")
    }
    /// Owner only: add an existing user by username. NotFound when there is no such user.
    pub async fn add_member(&self, actor: i64, tenant_id: i64, username: &str, role: Role, now: DateTime<Utc>) -> Result<Member, AccountError> {
        todo!("{actor} {tenant_id} {username} {role:?} {now}")
    }
    /// Owner only, or a member removing themselves. Refuse (Forbidden) to remove the last owner.
    pub async fn remove_member(&self, actor: i64, tenant_id: i64, user_id: i64) -> Result<(), AccountError> {
        todo!("{actor} {tenant_id} {user_id}")
    }

    /// Owner only: set a new webhook token and return it (shown once).
    pub async fn rotate_webhook_token(&self, actor: i64, tenant_id: i64) -> Result<String, AccountError> {
        todo!("{actor} {tenant_id}")
    }
    /// Tenant for a presented webhook token.
    pub async fn tenant_by_webhook_token(&self, token: &str) -> Result<Option<i64>, AccountError> {
        todo!("{token}")
    }
}
