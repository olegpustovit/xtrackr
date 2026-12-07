-- Customers are people. A merge keeps the lowest id and points the others at it.
CREATE TABLE customers (
    id          bigserial PRIMARY KEY,
    merged_into bigint REFERENCES customers (id),
    created_at  timestamptz NOT NULL
);

-- Identifiers are stored only as keyed HMAC-SHA256 of the normalised value.
-- kind: 1 = email, 2 = phone.
CREATE TABLE identifiers (
    kind        smallint    NOT NULL,
    hash        bytea       NOT NULL,
    customer_id bigint      NOT NULL REFERENCES customers (id),
    created_at  timestamptz NOT NULL,
    PRIMARY KEY (kind, hash)
);
CREATE INDEX identifiers_customer ON identifiers (customer_id);

-- Only browsers that have been resolved to a customer get a row.
CREATE TABLE browser_customers (
    browser_id  uuid        PRIMARY KEY,
    customer_id bigint      NOT NULL REFERENCES customers (id),
    created_at  timestamptz NOT NULL
);
CREATE INDEX browser_customers_customer ON browser_customers (customer_id);

-- No IP address and no raw user agent. browser_family is a small code (see event::BrowserFamily).
CREATE TABLE events (
    id             bigserial   PRIMARY KEY,
    client_id      uuid        NOT NULL UNIQUE,
    site           text        NOT NULL,
    browser_id     uuid,
    session_id     uuid,
    customer_id    bigint,
    ts             timestamptz NOT NULL,
    name           text        NOT NULL,
    path           text        NOT NULL,
    referrer       text,
    utm_source     text,
    utm_medium     text,
    utm_campaign   text,
    browser_family smallint    NOT NULL,
    order_id       text,
    value_cents    bigint,
    currency       text
);
CREATE INDEX events_site_ts ON events (site, ts);
CREATE INDEX events_unresolved ON events (browser_id, ts) WHERE customer_id IS NULL;
CREATE INDEX events_customer ON events (customer_id) WHERE customer_id IS NOT NULL;

-- One canonical row per order, however many times and from wherever it is reported.
CREATE TABLE orders (
    site         text        NOT NULL,
    order_id     text        NOT NULL,
    sources      text[]      NOT NULL,
    reports      integer     NOT NULL,
    browser_id   uuid,
    customer_id  bigint,
    value_cents  bigint,
    currency     text,
    path         text,
    referrer     text,
    utm_source   text,
    utm_medium   text,
    utm_campaign text,
    first_seen   timestamptz NOT NULL,
    updated_at   timestamptz NOT NULL,
    PRIMARY KEY (site, order_id)
);
CREATE INDEX orders_first_seen ON orders (site, first_seen);
