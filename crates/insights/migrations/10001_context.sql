-- Insights module tables. Version numbers start at 10001 so they never collide with core migrations;
-- both migrators run with ignore_missing so each tolerates the other's rows in _sqlx_migrations.

-- One row per collected event (same client_id as core events). Written only by the insights module.
CREATE TABLE IF NOT EXISTS event_context (
    client_id    uuid        PRIMARY KEY,
    site         text        NOT NULL,
    ts           timestamptz NOT NULL,
    ip           inet,                 -- full or truncated per workspace setting; NULL when off or no consent
    country      text,                 -- ISO 3166-1 alpha-2
    region       text,
    city         text,
    os           smallint    NOT NULL, -- see insights::ua::Os
    device       smallint    NOT NULL, -- see insights::ua::Device
    browser      smallint    NOT NULL, -- see insights::ua::Browser
    browser_ver  smallint,             -- major version
    screen_w     smallint,
    language     text,                 -- primary tag, e.g. "en", "de"
    utm_term     text,
    utm_content  text
);
CREATE INDEX IF NOT EXISTS event_context_site_ts ON event_context (site, ts);

-- Per-workspace settings. ip_mode: 0 off, 1 truncated (/24 IPv4, /48 IPv6), 2 full.
CREATE TABLE IF NOT EXISTS insights_settings (
    tenant_id bigint   PRIMARY KEY REFERENCES tenants (id) ON DELETE CASCADE,
    ip_mode   smallint NOT NULL DEFAULT 2
);
