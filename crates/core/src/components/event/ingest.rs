use std::time::Duration;

use sqlx::PgPool;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use super::Event;

#[derive(Debug, Clone, Copy)]
pub struct IngestConfig {
    /// Bounded queue length (events). A full queue rejects instead of growing.
    pub queue: usize,
    /// Maximum events per INSERT.
    pub batch: usize,
    /// Flush a partial batch after this long.
    pub flush: Duration,
}

#[derive(Debug, thiserror::Error)]
pub enum IngestError {
    #[error("ingest queue is full")]
    Full,
    #[error("ingest writer has stopped")]
    Closed,
}

enum Msg {
    Event(Event),
    Flush(oneshot::Sender<()>),
}

/// Cheap to clone handle to the single batching writer task.
#[derive(Clone)]
pub struct Ingest {
    tx: mpsc::Sender<Msg>,
}

impl Ingest {
    /// Spawn the writer on `tracker`. It drains and writes what is queued when `cancel` fires.
    pub fn spawn(pool: PgPool, config: IngestConfig, tracker: &TaskTracker, cancel: CancellationToken) -> Self {
        todo!("{pool:?} {config:?} {tracker:?} {cancel:?}")
    }
    /// Non-blocking submit for the HTTP path.
    pub fn try_submit(&self, event: Event) -> Result<(), IngestError> {
        todo!("{event:?}")
    }
    /// Waiting submit for the replay harness and bench (back-pressure instead of rejection).
    pub async fn submit(&self, event: Event) -> Result<(), IngestError> {
        todo!("{event:?}")
    }
    /// Resolve once everything submitted before this call is written.
    pub async fn flush(&self) -> Result<(), IngestError> {
        todo!()
    }
}
