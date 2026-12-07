//! xtrackr core: event ingest, identity resolution, order deduplication and reports.
//! No HTTP types here; the binary crate owns transport.

pub mod components;
pub mod db;
