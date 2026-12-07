//! Integration tests against real PostgreSQL (#[sqlx::test] creates a migrated database per test).
mod account;
mod event;
mod identity;
mod order;
mod stats;
