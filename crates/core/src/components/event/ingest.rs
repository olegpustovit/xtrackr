use std::time::Duration;

use sqlx::PgPool;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, sleep_until};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use super::{Event, repository::Batch};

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
    #[error("an ingest batch failed to write")]
    WriteFailed,
}

#[expect(
    clippy::large_enum_variant,
    reason = "keep queued events inline to avoid a per-event allocation"
)]
enum Msg {
    Event(Event),
    Flush(oneshot::Sender<Result<(), IngestError>>),
}

/// Cheap to clone handle to the single batching writer task.
#[derive(Clone)]
pub struct Ingest {
    tx: mpsc::Sender<Msg>,
}

impl Ingest {
    /// Spawn the writer on `tracker`. It drains and writes what is queued when `cancel` fires.
    pub fn spawn(
        pool: PgPool,
        config: IngestConfig,
        tracker: &TaskTracker,
        cancel: CancellationToken,
    ) -> Self {
        let (tx, rx) = mpsc::channel(config.queue);
        tracker.spawn(write_events(pool, config, rx, cancel));
        Self { tx }
    }

    /// Non-blocking submit for the HTTP path.
    pub fn try_submit(&self, event: Event) -> Result<(), IngestError> {
        self.tx
            .try_send(Msg::Event(event))
            .map_err(|error| match error {
                mpsc::error::TrySendError::Full(_) => IngestError::Full,
                mpsc::error::TrySendError::Closed(_) => IngestError::Closed,
            })
    }

    /// Waiting submit for the replay harness and bench (back-pressure instead of rejection).
    pub async fn submit(&self, event: Event) -> Result<(), IngestError> {
        self.tx
            .send(Msg::Event(event))
            .await
            .map_err(|_| IngestError::Closed)
    }

    /// Wait for preceding writes. Report any batch failure since the previous flush.
    pub async fn flush(&self) -> Result<(), IngestError> {
        let (ack, done) = oneshot::channel();
        self.tx
            .send(Msg::Flush(ack))
            .await
            .map_err(|_| IngestError::Closed)?;
        done.await.map_err(|_| IngestError::Closed)?
    }
}

async fn write_events(
    pool: PgPool,
    config: IngestConfig,
    mut rx: mpsc::Receiver<Msg>,
    cancel: CancellationToken,
) {
    let limit = config.batch.max(1);
    let mut messages = Vec::with_capacity(limit);
    let mut batch = Batch::with_capacity(limit);
    let mut deadline = Instant::now();
    let mut closing = false;
    let mut failed = false;

    loop {
        let remaining = limit - batch.len();
        let received = tokio::select! {
            biased;
            _ = cancel.cancelled(), if !closing => {
                rx.close();
                closing = true;
                continue;
            }
            _ = sleep_until(deadline), if batch.len() != 0 && !closing => {
                failed |= write_batch(&pool, &mut batch).await;
                continue;
            }
            received = rx.recv_many(&mut messages, remaining) => received,
        };
        if received == 0 {
            write_batch(&pool, &mut batch).await;
            return;
        }
        for message in messages.drain(..) {
            match message {
                Msg::Event(event) => {
                    if batch.len() == 0 {
                        deadline = Instant::now() + config.flush;
                    }
                    batch.push(event);
                }
                Msg::Flush(ack) => {
                    failed |= write_batch(&pool, &mut batch).await;
                    let result = if failed {
                        Err(IngestError::WriteFailed)
                    } else {
                        Ok(())
                    };
                    if ack.send(result).is_ok() {
                        failed = false;
                    }
                }
            }
        }
        if batch.len() == limit {
            failed |= write_batch(&pool, &mut batch).await;
        }
    }
}

async fn write_batch(pool: &PgPool, batch: &mut Batch<String>) -> bool {
    let result = batch.insert(pool).await;
    if let Err(error) = &result {
        let code = error.as_database_error().and_then(|error| error.code());
        tracing::error!(rows = batch.len(), sqlstate = ?code, "ingest batch failed");
    }
    batch.clear();
    result.is_err()
}
