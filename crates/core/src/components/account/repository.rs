use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use base64::prelude::*;
use chrono::{DateTime, Utc};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};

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
    Db(#[source] sqlx::Error),
    #[error("token generation failed")]
    Entropy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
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
    if !(3..=32).contains(&raw.len())
        || !raw
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        || !raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(AccountError::InvalidUsername);
    }
    Ok(raw.to_ascii_lowercase())
}

/// Lower-case host without scheme, port, path or trailing dot; letters, digits, '-' and '.'; at least one dot or "localhost".
pub fn normalize_host(raw: &str) -> Result<String, AccountError> {
    let host = raw.strip_suffix('.').unwrap_or(raw);
    if (!host.contains('.') && !host.eq_ignore_ascii_case("localhost"))
        || host.split('.').any(|label| {
            label.is_empty()
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return Err(AccountError::InvalidHost);
    }
    Ok(host.to_ascii_lowercase())
}

/// A new random 32-byte token, base64url without padding, and its SHA-256.
pub fn new_token() -> Result<(String, [u8; 32]), AccountError> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| AccountError::Entropy)?;
    let token = BASE64_URL_SAFE_NO_PAD.encode(bytes);
    let hash = token_hash(&token);
    Ok((token, hash))
}

/// SHA-256 of a presented token.
pub fn token_hash(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

impl From<sqlx::Error> for AccountError {
    fn from(error: sqlx::Error) -> Self {
        match error {
            sqlx::Error::RowNotFound => Self::NotFound,
            sqlx::Error::Database(ref db) if db.is_unique_violation() => Self::Conflict,
            other => Self::Db(other),
        }
    }
}

// A valid PHC string with the default work factors and output length.
const DUMMY_HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$eHRyYWNrci1kdW1teS1zYWx0$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

async fn hash_password(password: &str) -> Result<String, AccountError> {
    if !(10..=256).contains(&password.chars().count()) {
        return Err(AccountError::WeakPassword);
    }
    let password = password.to_owned();
    tokio::task::spawn_blocking(move || {
        Argon2::default()
            .hash_password(password.as_bytes())
            .map(|hash| hash.to_string())
            .map_err(|_| AccountError::Hash)
    })
    .await
    .map_err(|_| AccountError::Hash)?
}

async fn password_matches(password: &str, hash: Option<String>) -> Result<bool, AccountError> {
    let password = password.to_owned();
    tokio::task::spawn_blocking(move || {
        let verified = Argon2::default()
            .verify_password(password.as_bytes(), hash.as_deref().unwrap_or(DUMMY_HASH))
            .is_ok();
        verified && hash.is_some()
    })
    .await
    .map_err(|_| AccountError::Hash)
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
    pub async fn sign_up(
        &self,
        username: &str,
        password: &str,
        workspace: &str,
        now: DateTime<Utc>,
    ) -> Result<User, AccountError> {
        let username = normalize_username(username)?;
        let hash = hash_password(password).await?;
        let mut tx = self.pool.begin().await?;
        let id = sqlx::query_scalar!("INSERT INTO users (username, password_hash, created_at) VALUES ($1, $2, $3) RETURNING id", username, hash, now).fetch_one(&mut *tx).await?;
        insert_workspace(&mut tx, id, workspace, now).await?;
        tx.commit().await?;
        Ok(User {
            id,
            username,
            has_password: true,
        })
    }
    /// Create a user without a password (OIDC sign-up) and a workspace they own. Picks a free username
    /// from `preferred` (adding -2, -3, ... when taken), then links (issuer, subject).
    pub async fn sign_up_external(
        &self,
        preferred: &str,
        issuer: &str,
        subject: &str,
        workspace: &str,
        now: DateTime<Utc>,
    ) -> Result<User, AccountError> {
        let preferred = normalize_username(preferred)?;
        let mut tx = self.pool.begin().await?;
        let mut username = preferred.clone();
        let mut suffix = 2_u64;
        let id = loop {
            let id = sqlx::query_scalar!("INSERT INTO users (username, created_at) VALUES ($1, $2) ON CONFLICT (username) DO NOTHING RETURNING id", username, now).fetch_optional(&mut *tx).await?;
            if let Some(id) = id {
                break id;
            }
            let ending = format!("-{suffix}");
            let prefix = &preferred[..preferred.len().min(32 - ending.len())];
            username = format!("{prefix}{ending}");
            suffix += 1;
        };
        insert_identity(&mut tx, id, issuer, subject, now).await?;
        insert_workspace(&mut tx, id, workspace, now).await?;
        tx.commit().await?;
        Ok(User {
            id,
            username,
            has_password: false,
        })
    }
    /// Check a password. Unknown users and users without a password take the same time (verify against a dummy hash).
    pub async fn verify_password(
        &self,
        username: &str,
        password: &str,
    ) -> Result<User, AccountError> {
        let username = normalize_username(username).unwrap_or_default();
        let row = sqlx::query!(
            "SELECT id, username, password_hash FROM users WHERE username = $1",
            username
        )
        .fetch_optional(&self.pool)
        .await?;
        if let Some(row) = row {
            if password_matches(password, row.password_hash).await? {
                return Ok(User {
                    id: row.id,
                    username: row.username,
                    has_password: true,
                });
            }
        } else {
            password_matches(password, None).await?;
        }
        Err(AccountError::BadCredentials)
    }
    pub async fn set_password(
        &self,
        user_id: i64,
        current: Option<&str>,
        new: &str,
    ) -> Result<(), AccountError> {
        let previous =
            sqlx::query_scalar!("SELECT password_hash FROM users WHERE id = $1", user_id)
                .fetch_one(&self.pool)
                .await?;
        if let Some(previous_hash) = &previous {
            let current = current.ok_or(AccountError::BadCredentials)?;
            if !password_matches(current, Some(previous_hash.clone())).await? {
                return Err(AccountError::BadCredentials);
            }
        }
        let hash = hash_password(new).await?;
        let updated = sqlx::query!("UPDATE users SET password_hash = $2 WHERE id = $1 AND password_hash IS NOT DISTINCT FROM $3", user_id, hash, previous).execute(&self.pool).await?;
        if updated.rows_affected() == 0 {
            return Err(AccountError::BadCredentials);
        }
        Ok(())
    }

    /// Start a session; returns the token for the cookie.
    pub async fn create_session(
        &self,
        user_id: i64,
        now: DateTime<Utc>,
        days: i64,
    ) -> Result<String, AccountError> {
        let expires_at = chrono::TimeDelta::try_days(days)
            .and_then(|duration| now.checked_add_signed(duration))
            .ok_or_else(|| sqlx::Error::InvalidArgument("invalid session lifetime".into()))?;
        let (token, hash) = new_token()?;
        sqlx::query!("INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ($1, $2, $3, $4)", &hash[..], user_id, now, expires_at).execute(&self.pool).await?;
        Ok(token)
    }
    /// The user of a live session, or None.
    pub async fn session_user(
        &self,
        token: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<User>, AccountError> {
        Ok(sqlx::query_as!(
            User,
            r#"SELECT u.id, u.username, u.password_hash IS NOT NULL AS "has_password!"
       FROM sessions s JOIN users u ON u.id = s.user_id
       WHERE s.token_hash = $1 AND s.expires_at > $2"#,
            &token_hash(token)[..],
            now
        )
        .fetch_optional(&self.pool)
        .await?)
    }
    pub async fn end_session(&self, token: &str) -> Result<(), AccountError> {
        sqlx::query!(
            "DELETE FROM sessions WHERE token_hash = $1",
            &token_hash(token)[..]
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }
    /// Delete expired sessions; returns rows deleted.
    pub async fn purge_sessions(&self, now: DateTime<Utc>) -> Result<u64, AccountError> {
        Ok(
            sqlx::query!("DELETE FROM sessions WHERE expires_at <= $1", now)
                .execute(&self.pool)
                .await?
                .rows_affected(),
        )
    }

    /// External identity -> user.
    pub async fn user_by_identity(
        &self,
        issuer: &str,
        subject: &str,
    ) -> Result<Option<User>, AccountError> {
        Ok(sqlx::query_as!(
            User,
            r#"SELECT u.id, u.username, u.password_hash IS NOT NULL AS "has_password!"
       FROM user_identities i JOIN users u ON u.id = i.user_id
       WHERE i.issuer = $1 AND i.subject = $2"#,
            issuer,
            subject
        )
        .fetch_optional(&self.pool)
        .await?)
    }
    /// Link; Conflict if the subject is linked to another user or the user already has a link for this issuer.
    pub async fn link_identity(
        &self,
        user_id: i64,
        issuer: &str,
        subject: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AccountError> {
        insert_identity(
            &mut *self.pool.acquire().await?,
            user_id,
            issuer,
            subject,
            now,
        )
        .await
    }
    /// Refuse (Forbidden) when the user has no password, so they cannot lock themselves out.
    pub async fn unlink_identity(&self, user_id: i64, issuer: &str) -> Result<(), AccountError> {
        let allowed = sqlx::query_scalar!(
    r#"WITH eligible AS (SELECT id FROM users WHERE id = $1 AND password_hash IS NOT NULL),
       removed AS (DELETE FROM user_identities WHERE user_id IN (SELECT id FROM eligible) AND issuer = $2)
       SELECT EXISTS (SELECT 1 FROM eligible) AS "allowed!""#,
    user_id, issuer
).fetch_one(&self.pool).await?;
        if !allowed {
            return Err(AccountError::Forbidden);
        }
        Ok(())
    }
    pub async fn has_identity(&self, user_id: i64, issuer: &str) -> Result<bool, AccountError> {
        Ok(sqlx::query_scalar!(r#"SELECT EXISTS (SELECT 1 FROM user_identities WHERE user_id = $1 AND issuer = $2) AS "linked!""#, user_id, issuer).fetch_one(&self.pool).await?)
    }

    /// Workspaces the user belongs to, with role and sites, ordered by id.
    pub async fn workspaces(&self, user_id: i64) -> Result<Vec<Workspace>, AccountError> {
        Ok(sqlx::query_as!(Workspace,
    r#"SELECT t.id, t.name, m.role AS "role!: Role",
              ARRAY(SELECT s.host FROM sites s WHERE s.tenant_id = t.id ORDER BY s.host) AS "sites!",
              t.webhook_token_hash IS NOT NULL AS "webhook!"
       FROM memberships m JOIN tenants t ON t.id = m.tenant_id
       WHERE m.user_id = $1 ORDER BY t.id"#,
    user_id
).fetch_all(&self.pool).await?)
    }
    /// Create a workspace owned by the user.
    pub async fn create_workspace(
        &self,
        user_id: i64,
        name: &str,
        now: DateTime<Utc>,
    ) -> Result<Workspace, AccountError> {
        let mut tx = self.pool.begin().await?;
        let id = insert_workspace(&mut tx, user_id, name, now).await?;
        tx.commit().await?;
        Ok(Workspace {
            id,
            name: name.into(),
            role: Role::Owner,
            sites: Vec::new(),
            webhook: false,
        })
    }
    /// The user's role in a workspace; None when not a member.
    pub async fn role(&self, user_id: i64, tenant_id: i64) -> Result<Option<Role>, AccountError> {
        membership_role(&mut *self.pool.acquire().await?, user_id, tenant_id).await
    }
    /// Tenant owning a site host, if the user is a member of it (for report access checks).
    pub async fn site_tenant_for_user(
        &self,
        user_id: i64,
        host: &str,
    ) -> Result<Option<i64>, AccountError> {
        Ok(sqlx::query_scalar!("SELECT s.tenant_id FROM sites s JOIN memberships m ON m.tenant_id = s.tenant_id WHERE m.user_id = $1 AND s.host = $2", user_id, host).fetch_optional(&self.pool).await?)
    }

    /// Owner only. Conflict when the host belongs to any workspace.
    pub async fn add_site(
        &self,
        actor: i64,
        tenant_id: i64,
        host: &str,
        now: DateTime<Utc>,
    ) -> Result<String, AccountError> {
        let mut tx = self.pool.begin().await?;
        require_owner(&mut tx, actor, tenant_id).await?;
        let host = normalize_host(host)?;
        sqlx::query!(
            "INSERT INTO sites (host, tenant_id, created_at) VALUES ($1, $2, $3)",
            host,
            tenant_id,
            now
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(host)
    }
    /// Owner only. Stops collection for the host; stored events stay.
    pub async fn remove_site(
        &self,
        actor: i64,
        tenant_id: i64,
        host: &str,
    ) -> Result<(), AccountError> {
        let mut tx = self.pool.begin().await?;
        require_owner(&mut tx, actor, tenant_id).await?;
        let host = normalize_host(host)?;
        sqlx::query!(
            "DELETE FROM sites WHERE tenant_id = $1 AND host = $2",
            tenant_id,
            host
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn members(&self, actor: i64, tenant_id: i64) -> Result<Vec<Member>, AccountError> {
        let members = sqlx::query_as!(
            Member,
            r#"SELECT m.user_id, u.username, m.role AS "role!: Role"
       FROM memberships m JOIN users u ON u.id = m.user_id
       WHERE m.tenant_id = $1 AND EXISTS (
           SELECT 1 FROM memberships WHERE tenant_id = $1 AND user_id = $2
       ) ORDER BY u.username"#,
            tenant_id,
            actor
        )
        .fetch_all(&self.pool)
        .await?;
        if members.is_empty() {
            return Err(AccountError::NotFound);
        }
        Ok(members)
    }
    /// Owner only: add an existing user by username. NotFound when there is no such user.
    pub async fn add_member(
        &self,
        actor: i64,
        tenant_id: i64,
        username: &str,
        role: Role,
        now: DateTime<Utc>,
    ) -> Result<Member, AccountError> {
        let mut tx = self.pool.begin().await?;
        require_owner(&mut tx, actor, tenant_id).await?;
        let username = normalize_username(username).map_err(|_| AccountError::NotFound)?;
        let role_text = match role {
            Role::Owner => "owner",
            Role::Member => "member",
        };
        let user_id = sqlx::query_scalar!("INSERT INTO memberships (tenant_id, user_id, role, created_at) SELECT $1, id, $3, $4 FROM users WHERE username = $2 RETURNING user_id", tenant_id, username, role_text, now).fetch_one(&mut *tx).await?;
        tx.commit().await?;
        Ok(Member {
            user_id,
            username,
            role,
        })
    }
    /// Owner only, or a member removing themselves. Refuse (Forbidden) to remove the last owner.
    pub async fn remove_member(
        &self,
        actor: i64,
        tenant_id: i64,
        user_id: i64,
    ) -> Result<(), AccountError> {
        let mut tx = self.pool.begin().await?;
        let role = lock_workspace_role(&mut tx, actor, tenant_id).await?;
        if role != Role::Owner && actor != user_id {
            return Err(AccountError::Forbidden);
        }
        if membership_role(&mut tx, user_id, tenant_id).await? == Some(Role::Owner) {
            let other_owner = sqlx::query_scalar!(r#"SELECT EXISTS (SELECT 1 FROM memberships WHERE tenant_id = $1 AND user_id <> $2 AND role = 'owner') AS "other_owner!""#, tenant_id, user_id).fetch_one(&mut *tx).await?;
            if !other_owner {
                return Err(AccountError::Forbidden);
            }
        }
        sqlx::query!(
            "DELETE FROM memberships WHERE tenant_id = $1 AND user_id = $2",
            tenant_id,
            user_id
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Owner only: set a new webhook token and return it (shown once).
    pub async fn rotate_webhook_token(
        &self,
        actor: i64,
        tenant_id: i64,
    ) -> Result<String, AccountError> {
        let mut tx = self.pool.begin().await?;
        require_owner(&mut tx, actor, tenant_id).await?;
        let (token, hash) = new_token()?;
        sqlx::query!(
            "UPDATE tenants SET webhook_token_hash = $2 WHERE id = $1",
            tenant_id,
            &hash[..]
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(token)
    }
    /// Tenant for a presented webhook token.
    pub async fn tenant_by_webhook_token(&self, token: &str) -> Result<Option<i64>, AccountError> {
        Ok(sqlx::query_scalar!(
            "SELECT id FROM tenants WHERE webhook_token_hash = $1",
            &token_hash(token)[..]
        )
        .fetch_optional(&self.pool)
        .await?)
    }
}

async fn insert_identity(
    conn: &mut PgConnection,
    user_id: i64,
    issuer: &str,
    subject: &str,
    now: DateTime<Utc>,
) -> Result<(), AccountError> {
    sqlx::query!("INSERT INTO user_identities (issuer, subject, user_id, created_at) VALUES ($1, $2, $3, $4)", issuer, subject, user_id, now).execute(conn).await?;
    Ok(())
}

async fn insert_workspace(
    conn: &mut PgConnection,
    user_id: i64,
    name: &str,
    now: DateTime<Utc>,
) -> Result<i64, AccountError> {
    let id = sqlx::query_scalar!(
        "INSERT INTO tenants (name, created_at) VALUES ($1, $2) RETURNING id",
        name,
        now
    )
    .fetch_one(&mut *conn)
    .await?;
    sqlx::query!("INSERT INTO memberships (tenant_id, user_id, role, created_at) VALUES ($1, $2, 'owner', $3)", id, user_id, now).execute(conn).await?;
    Ok(id)
}

async fn membership_role(
    conn: &mut PgConnection,
    user_id: i64,
    tenant_id: i64,
) -> Result<Option<Role>, AccountError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT role AS "role!: Role" FROM memberships WHERE user_id = $1 AND tenant_id = $2"#,
        user_id,
        tenant_id
    )
    .fetch_optional(conn)
    .await?)
}

async fn lock_workspace_role(
    conn: &mut PgConnection,
    actor: i64,
    tenant_id: i64,
) -> Result<Role, AccountError> {
    // Serialize workspace mutations before reading the membership or counting owners.
    sqlx::query_scalar!("SELECT t.id FROM tenants t JOIN memberships m ON m.tenant_id = t.id WHERE t.id = $1 AND m.user_id = $2 FOR NO KEY UPDATE OF t", tenant_id, actor).fetch_one(&mut *conn).await?;
    membership_role(conn, actor, tenant_id)
        .await?
        .ok_or(AccountError::NotFound)
}

async fn require_owner(
    conn: &mut PgConnection,
    actor: i64,
    tenant_id: i64,
) -> Result<(), AccountError> {
    if lock_workspace_role(conn, actor, tenant_id).await? != Role::Owner {
        return Err(AccountError::Forbidden);
    }
    Ok(())
}
