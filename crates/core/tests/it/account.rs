use base64::prelude::*;
use chrono::{TimeDelta, Utc};
use sqlx::PgPool;
use xtrackr_core::components::account::{
    AccountError, Accounts, Role, SiteDirectory, normalize_email, normalize_host, token_hash,
};

const ISSUER: &str = "https://id.example.test";
const PASSWORD: &str = "test-password";

#[sqlx::test]
async fn normalization() {
    assert_eq!(
        normalize_email("  A.b+Tag@Example.COM  ").unwrap(),
        "a.b+tag@example.com"
    );
    assert!(normalize_email(&format!("{}@a.test", "a".repeat(247))).is_ok());
    for invalid in [
        "",
        "alice.example.com",
        "@example.com",
        "alice@",
        "alice@example",
        "alice@ex ample.com",
        "alice@@example.com",
        &format!("{}@a.test", "a".repeat(248)),
    ] {
        assert!(matches!(
            normalize_email(invalid),
            Err(AccountError::InvalidEmail)
        ));
    }
    assert_eq!(
        normalize_host("SHOP.Example.Com.").unwrap(),
        "shop.example.com"
    );
    assert_eq!(normalize_host("LOCALHOST").unwrap(), "localhost");
    for invalid in [
        "",
        ".",
        "example",
        "example..com",
        "https://example.com",
        "example.com:43",
        "example.com/path",
        "a_b.test",
    ] {
        assert!(matches!(
            normalize_host(invalid),
            Err(AccountError::InvalidHost)
        ));
    }
}

#[sqlx::test]
async fn password_signup_and_login(pool: PgPool) {
    let accounts = Accounts::new(pool);
    let now = Utc::now();
    let user = accounts
        .sign_up(" Alice@Example.com ", PASSWORD, "First", now)
        .await
        .unwrap();
    assert!(user.has_password);
    assert_eq!(user.email, "alice@example.com");
    let workspace = accounts.workspaces(user.id).await.unwrap().remove(0);
    assert_eq!(workspace.role, Role::Owner);
    assert_eq!(workspace.name, "First");
    assert_eq!(
        accounts
            .verify_password(" ALICE@EXAMPLE.COM ", PASSWORD)
            .await
            .unwrap(),
        user
    );
    assert_eq!(
        accounts.user_by_email(" ALICE@EXAMPLE.COM ").await.unwrap(),
        Some(user)
    );
    assert!(
        accounts
            .user_by_email("unknown@example.com")
            .await
            .unwrap()
            .is_none()
    );
    for (email, password) in [
        ("alice@example.com", "wrong-password"),
        ("unknown@example.com", PASSWORD),
        ("invalid", PASSWORD),
    ] {
        assert!(matches!(
            accounts.verify_password(email, password).await,
            Err(AccountError::BadCredentials)
        ));
    }
    assert!(matches!(
        accounts
            .sign_up("Alice@example.com", PASSWORD, "Duplicate", now)
            .await,
        Err(AccountError::Conflict)
    ));
    assert!(matches!(
        accounts
            .sign_up("Bobby@example.com", "too short", "Weak", now)
            .await,
        Err(AccountError::WeakPassword)
    ));
}

#[sqlx::test]
async fn sessions(pool: PgPool) {
    let accounts = Accounts::new(pool.clone());
    let now = Utc::now();
    let user = accounts
        .sign_up_external("alice@example.com", ISSUER, "1", "First", now)
        .await
        .unwrap();
    let token = accounts.create_session(user.id, now, 1).await.unwrap();
    assert_eq!(BASE64_URL_SAFE_NO_PAD.decode(&token).unwrap().len(), 32);
    let stored = sqlx::query_scalar!("SELECT token_hash FROM sessions")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(stored, token_hash(&token));
    assert_eq!(
        accounts.session_user(&token, now).await.unwrap(),
        Some(user.clone())
    );
    assert!(
        accounts
            .session_user("unknown", now)
            .await
            .unwrap()
            .is_none()
    );
    let expires = now + TimeDelta::days(1);
    assert!(
        accounts
            .session_user(&token, expires)
            .await
            .unwrap()
            .is_none()
    );
    let ended = accounts.create_session(user.id, now, 2).await.unwrap();
    let live = accounts.create_session(user.id, now, 2).await.unwrap();
    accounts.end_session(&ended).await.unwrap();
    assert!(accounts.session_user(&ended, now).await.unwrap().is_none());
    assert_eq!(accounts.purge_sessions(expires).await.unwrap(), 1);
    assert_eq!(accounts.purge_sessions(expires).await.unwrap(), 0);
    assert_eq!(
        accounts.session_user(&live, expires).await.unwrap(),
        Some(user)
    );
}

#[sqlx::test]
async fn external_signup_and_links(pool: PgPool) {
    let accounts = Accounts::new(pool);
    let now = Utc::now();
    let alice = accounts
        .sign_up_external("Alice@example.com", ISSUER, "1", "First", now)
        .await
        .unwrap();
    assert!(matches!(
        accounts
            .sign_up_external("alice@example.com", ISSUER, "2", "Duplicate", now)
            .await,
        Err(AccountError::Conflict)
    ));
    let second = accounts
        .sign_up_external("alice+second@example.com", ISSUER, "2", "Second", now)
        .await
        .unwrap();
    assert_eq!(alice.email, "alice@example.com");
    assert_eq!(second.email, "alice+second@example.com");
    assert!(!alice.has_password);
    assert_eq!(
        accounts.user_by_identity(ISSUER, "2").await.unwrap(),
        Some(second.clone())
    );
    assert!(matches!(
        accounts.link_identity(second.id, ISSUER, "3", now).await,
        Err(AccountError::Conflict)
    ));
    let other_issuer = "https://other.example.test";
    accounts
        .link_identity(alice.id, other_issuer, "1", now)
        .await
        .unwrap();
    assert!(matches!(
        accounts
            .link_identity(second.id, other_issuer, "1", now)
            .await,
        Err(AccountError::Conflict)
    ));
    assert!(matches!(
        accounts.unlink_identity(alice.id, ISSUER).await,
        Err(AccountError::Forbidden)
    ));
    assert!(accounts.has_identity(alice.id, ISSUER).await.unwrap());
    assert!(matches!(
        accounts
            .verify_password("alice@example.com", PASSWORD)
            .await,
        Err(AccountError::BadCredentials)
    ));
    assert!(matches!(
        accounts
            .sign_up_external("alice+third@example.com", ISSUER, "1", "Conflict", now)
            .await,
        Err(AccountError::Conflict)
    ));
    let third = accounts
        .sign_up_external("alice+third@example.com", ISSUER, "3", "Third", now)
        .await
        .unwrap();
    assert_eq!(third.email, "alice+third@example.com");
    assert!(
        accounts
            .user_by_identity(ISSUER, "unknown")
            .await
            .unwrap()
            .is_none()
    );
}

#[sqlx::test]
async fn set_password_and_unlink(pool: PgPool) {
    let accounts = Accounts::new(pool);
    let now = Utc::now();
    let user = accounts
        .sign_up_external("Alice@example.com", ISSUER, "1", "First", now)
        .await
        .unwrap();
    accounts
        .set_password(user.id, None, PASSWORD)
        .await
        .unwrap();
    assert!(matches!(
        accounts.set_password(user.id, None, "new-password").await,
        Err(AccountError::BadCredentials)
    ));
    accounts
        .set_password(user.id, Some(PASSWORD), "new-password")
        .await
        .unwrap();
    let updated = accounts
        .verify_password("alice@example.com", "new-password")
        .await
        .unwrap();
    assert!(updated.has_password);
    accounts.unlink_identity(user.id, ISSUER).await.unwrap();
    assert!(!accounts.has_identity(user.id, ISSUER).await.unwrap());
}

#[sqlx::test]
async fn workspaces_sites_and_directory(pool: PgPool) {
    let accounts = Accounts::new(pool.clone());
    let now = Utc::now();
    let alice = accounts
        .sign_up_external("alice@example.com", ISSUER, "1", "First", now)
        .await
        .unwrap();
    let bob = accounts
        .sign_up_external("bobby@example.com", ISSUER, "2", "Second", now)
        .await
        .unwrap();
    let first = accounts.workspaces(alice.id).await.unwrap().remove(0);
    let extra = accounts
        .create_workspace(alice.id, "Extra", now)
        .await
        .unwrap();
    assert_eq!(extra.role, Role::Owner);
    let second = accounts.workspaces(bob.id).await.unwrap().remove(0);
    assert_eq!(
        accounts
            .add_site(alice.id, first.id, "Z.Example.COM.", now)
            .await
            .unwrap(),
        "z.example.com"
    );
    let directory = SiteDirectory::load(&pool).await.unwrap();
    assert_eq!(directory.tenant_of("z.example.com"), Some(first.id));
    assert_eq!(directory.tenant_of("Z.Example.COM"), None);
    accounts
        .add_site(alice.id, first.id, "a.example.com", now)
        .await
        .unwrap();
    assert_eq!(directory.tenant_of("a.example.com"), None);
    assert!(matches!(
        accounts
            .add_site(bob.id, second.id, "z.example.com", now)
            .await,
        Err(AccountError::Conflict)
    ));
    assert_eq!(
        accounts
            .site_tenant_for_user(bob.id, "z.example.com")
            .await
            .unwrap(),
        None
    );
    assert!(matches!(
        accounts
            .add_site(bob.id, first.id, "b.example.com", now)
            .await,
        Err(AccountError::NotFound)
    ));
    accounts
        .add_member(alice.id, first.id, "BOBBY@example.com", Role::Member, now)
        .await
        .unwrap();
    assert!(matches!(
        accounts
            .add_site(bob.id, first.id, "b.example.com", now)
            .await,
        Err(AccountError::Forbidden)
    ));
    assert_eq!(
        accounts
            .site_tenant_for_user(bob.id, "z.example.com")
            .await
            .unwrap(),
        Some(first.id)
    );
    let listing = accounts.workspaces(bob.id).await.unwrap();
    assert_eq!(listing.len(), 2);
    assert_eq!((listing[0].id, listing[0].role), (first.id, Role::Member));
    assert_eq!(listing[0].sites, ["a.example.com", "z.example.com"]);
    assert_eq!(listing[1], second);
    assert_eq!(accounts.workspaces(alice.id).await.unwrap()[1], extra);
    accounts
        .remove_site(alice.id, first.id, "z.example.com")
        .await
        .unwrap();
    directory.reload(&pool).await.unwrap();
    assert_eq!(directory.tenant_of("z.example.com"), None);
    assert_eq!(directory.tenant_of("a.example.com"), Some(first.id));
}

#[sqlx::test]
async fn membership_and_webhook(pool: PgPool) {
    let accounts = Accounts::new(pool);
    let now = Utc::now();
    let alice = accounts
        .sign_up_external("alice@example.com", ISSUER, "1", "First", now)
        .await
        .unwrap();
    let bob = accounts
        .sign_up_external("bobby@example.com", ISSUER, "2", "Second", now)
        .await
        .unwrap();
    let id = accounts.workspaces(alice.id).await.unwrap()[0].id;
    assert!(matches!(
        accounts.members(bob.id, id).await,
        Err(AccountError::NotFound)
    ));
    assert!(matches!(
        accounts
            .add_member(alice.id, id, "unknown@example.com", Role::Member, now)
            .await,
        Err(AccountError::NotFound)
    ));
    let member = accounts
        .add_member(alice.id, id, "bobby@example.com", Role::Member, now)
        .await
        .unwrap();
    assert_eq!(member.user_id, bob.id);
    assert_eq!(member.email, bob.email);
    assert_eq!(accounts.members(bob.id, id).await.unwrap()[1], member);
    assert!(matches!(
        accounts
            .add_member(alice.id, id, "bobby@example.com", Role::Member, now)
            .await,
        Err(AccountError::Conflict)
    ));
    assert!(matches!(
        accounts.remove_member(bob.id, id, alice.id).await,
        Err(AccountError::Forbidden)
    ));
    assert!(matches!(
        accounts.rotate_webhook_token(bob.id, id).await,
        Err(AccountError::Forbidden)
    ));
    accounts.remove_member(bob.id, id, bob.id).await.unwrap();
    assert_eq!(accounts.role(bob.id, id).await.unwrap(), None);
    assert!(matches!(
        accounts.rotate_webhook_token(bob.id, id).await,
        Err(AccountError::NotFound)
    ));
    assert!(matches!(
        accounts.remove_member(alice.id, id, alice.id).await,
        Err(AccountError::Forbidden)
    ));
    let old = accounts.rotate_webhook_token(alice.id, id).await.unwrap();
    assert!(accounts.workspaces(alice.id).await.unwrap()[0].webhook);
    assert_eq!(
        accounts.tenant_by_webhook_token(&old).await.unwrap(),
        Some(id)
    );
    let current = accounts.rotate_webhook_token(alice.id, id).await.unwrap();
    assert_eq!(accounts.tenant_by_webhook_token(&old).await.unwrap(), None);
    assert_eq!(
        accounts.tenant_by_webhook_token(&current).await.unwrap(),
        Some(id)
    );
    accounts
        .add_member(alice.id, id, "bobby@example.com", Role::Owner, now)
        .await
        .unwrap();
    let (a, b) = tokio::join!(
        accounts.remove_member(alice.id, id, alice.id),
        accounts.remove_member(bob.id, id, bob.id)
    );
    assert!(matches!(
        (a, b),
        (Ok(()), Err(AccountError::Forbidden)) | (Err(AccountError::Forbidden), Ok(()))
    ));
    let remaining = accounts
        .role(alice.id, id)
        .await
        .unwrap()
        .or(accounts.role(bob.id, id).await.unwrap())
        .unwrap();
    assert_eq!(remaining, Role::Owner);
}
