-- Multi-tenancy: workspaces (tenants) own sites; users join workspaces; sessions for the dashboard.
CREATE TABLE tenants (
    id                 bigserial   PRIMARY KEY,
    name               text        NOT NULL,
    -- SHA-256 of the workspace's order-webhook token; NULL means the webhook is off.
    webhook_token_hash bytea       UNIQUE,
    created_at         timestamptz NOT NULL
);

-- username is stored lower-case. password_hash is an argon2id PHC string; NULL for users who only sign in with OIDC.
CREATE TABLE users (
    id            bigserial   PRIMARY KEY,
    username      text        NOT NULL UNIQUE,
    password_hash text,
    created_at    timestamptz NOT NULL
);

-- External sign-in (OIDC, e.g. Microapps ID): one subject per issuer, one link per user and issuer.
CREATE TABLE user_identities (
    issuer     text        NOT NULL,
    subject    text        NOT NULL,
    user_id    bigint      NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    created_at timestamptz NOT NULL,
    PRIMARY KEY (issuer, subject),
    UNIQUE (user_id, issuer)
);

CREATE TABLE memberships (
    tenant_id  bigint      NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    user_id    bigint      NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    role       text        NOT NULL CHECK (role IN ('owner', 'member')),
    created_at timestamptz NOT NULL,
    PRIMARY KEY (tenant_id, user_id)
);
CREATE INDEX memberships_user ON memberships (user_id);

-- host is lower-case and unique across all workspaces. Events keep their site host as before.
CREATE TABLE sites (
    host       text        PRIMARY KEY,
    tenant_id  bigint      NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    created_at timestamptz NOT NULL
);
CREATE INDEX sites_tenant ON sites (tenant_id);

-- Only the SHA-256 of the session token is stored.
CREATE TABLE sessions (
    token_hash bytea       PRIMARY KEY,
    user_id    bigint      NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    expires_at timestamptz NOT NULL,
    created_at timestamptz NOT NULL
);
CREATE INDEX sessions_user ON sessions (user_id);

-- Identity resolution is scoped to a workspace: the same email on two workspaces is two customers.
-- These tables were empty in every deployment when this migration was written.
ALTER TABLE customers ADD COLUMN tenant_id bigint NOT NULL REFERENCES tenants (id);
ALTER TABLE identifiers ADD COLUMN tenant_id bigint NOT NULL REFERENCES tenants (id);
ALTER TABLE identifiers DROP CONSTRAINT identifiers_pkey, ADD PRIMARY KEY (tenant_id, kind, hash);
ALTER TABLE browser_customers ADD COLUMN tenant_id bigint NOT NULL REFERENCES tenants (id);
ALTER TABLE browser_customers DROP CONSTRAINT browser_customers_pkey, ADD PRIMARY KEY (tenant_id, browser_id);
