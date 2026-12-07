//! Event model and the batched ingest writer.
mod ingest;
mod model;
mod repository;

pub use ingest::{Ingest, IngestConfig, IngestError};
pub use model::{BrowserFamily, Event};
pub use repository::insert_batch;
