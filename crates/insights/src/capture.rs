//! Inline event context and bounded batch writes.
use crate::{
    geo::Geo,
    settings::{IpMode, truncate},
    ua::{self, Browser, Device, Os},
};
use chrono::{DateTime, Utc};
use sqlx::{
    Encode, PgPool, Postgres, Type,
    encode::IsNull,
    error::BoxDynError,
    postgres::{PgArgumentBuffer, PgHasArrayType, PgTypeInfo},
};
use std::{
    collections::VecDeque,
    net::IpAddr,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::{Notify, Semaphore, TryAcquireError, oneshot},
    time::{Instant, sleep_until},
};
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Inline<const N: usize> {
    bytes: [u8; N],
    len: u8,
}

impl<const N: usize> Inline<N> {
    pub fn new(value: &str) -> Self {
        let mut len = value.len().min(N).min(u8::MAX.into());
        while !value.is_char_boundary(len) {
            len -= 1;
        }
        // PostgreSQL text rejects NUL bytes, including in otherwise valid JSON strings.
        len = value[..len].find('\0').unwrap_or(len);
        let mut bytes = [0; N];
        bytes[..len].copy_from_slice(&value.as_bytes()[..len]);
        Self {
            bytes,
            len: len as u8,
        }
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..usize::from(self.len)]).unwrap_or_default()
    }
}

impl<const N: usize> std::fmt::Write for Inline<N> {
    fn write_str(&mut self, value: &str) -> std::fmt::Result {
        let len = usize::from(self.len);
        let end = len + value.len();
        let dest = self.bytes.get_mut(len..end).ok_or(std::fmt::Error)?;
        self.len = u8::try_from(end).map_err(|_| std::fmt::Error)?;
        dest.copy_from_slice(value.as_bytes());
        Ok(())
    }
}

impl<const N: usize> std::fmt::Debug for Inline<N> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.as_str().fmt(out)
    }
}
impl<const N: usize> Type<Postgres> for Inline<N> {
    fn type_info() -> PgTypeInfo {
        <&str as Type<Postgres>>::type_info()
    }
}
impl<const N: usize> PgHasArrayType for Inline<N> {
    fn array_type_info() -> PgTypeInfo {
        <&str as PgHasArrayType>::array_type_info()
    }
}
impl<'q, const N: usize> Encode<'q, Postgres> for Inline<N> {
    fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        <&str as Encode<Postgres>>::encode_by_ref(&self.as_str(), buf)
    }
}

#[derive(Clone, Copy)]
pub struct Context {
    pub client_id: Uuid,
    pub site_ref: Inline<253>,
    pub ts: DateTime<Utc>,
    pub ip: Option<IpAddr>,
    pub country: Option<[u8; 2]>,
    pub region: Option<Inline<48>>,
    pub city: Option<Inline<48>>,
    pub os: Os,
    pub device: Device,
    pub browser: Browser,
    pub browser_major: Option<i16>,
    pub screen_w: Option<i16>,
    pub language: Option<Inline<3>>,
    pub utm_term: Option<Inline<128>>,
    pub utm_content: Option<Inline<128>>,
}

#[expect(
    clippy::too_many_arguments,
    reason = "borrow event fields directly from the caller"
)]
pub fn build(
    client_id: Uuid,
    site_ref: &str,
    ts: DateTime<Utc>,
    ua: &str,
    accept_language: &str,
    ip: Option<IpAddr>,
    ip_mode: IpMode,
    consent: bool,
    screen_w: Option<i16>,
    utm_term: Option<&str>,
    utm_content: Option<&str>,
    geo: Option<&Geo>,
) -> Context {
    let place = ip.and_then(|ip| geo?.lookup(ip));
    let ip = ip.filter(|_| consent).and_then(|ip| truncate(ip, ip_mode));
    let ua = ua::parse(ua);
    Context {
        client_id,
        site_ref: Inline::new(site_ref),
        ts,
        ip,
        country: place.and_then(|place| place.country),
        region: place.and_then(|place| place.region),
        city: place.and_then(|place| place.city),
        os: ua.os,
        device: ua.device,
        browser: ua.browser,
        browser_major: ua.browser_major,
        screen_w,
        language: language(accept_language),
        utm_term: utm_term.map(Inline::new),
        utm_content: utm_content.map(Inline::new),
    }
}

pub fn language(header: &str) -> Option<Inline<3>> {
    let first = header.split([',', ';']).next()?.trim();
    let tag = first.split('-').next()?;
    if !(2..=3).contains(&tag.len()) || !tag.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        return None;
    }
    let mut tag = Inline::new(tag);
    tag.bytes.make_ascii_lowercase();
    Some(tag)
}

#[derive(Debug, Clone, Copy)]
pub struct Config {
    pub queue: usize,
    pub batch: usize,
    pub flush: Duration,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("capture queue is full")]
    Full,
    #[error("capture writer has stopped")]
    Closed,
    #[error("a capture batch failed to write")]
    WriteFailed,
}

#[expect(clippy::large_enum_variant, reason = "keep queued events inline")]
enum Message {
    Event(Context),
    Flush(oneshot::Sender<Result<(), Error>>),
}

// A preallocated ring avoids allocating message blocks on the submit path under bursty load.
struct Queue {
    messages: Mutex<VecDeque<Message>>,
    slots: Semaphore,
    ready: Notify,
}

impl Queue {
    fn push(&self, message: Message, slot: tokio::sync::SemaphorePermit<'_>) -> Result<(), Error> {
        let mut messages = self.messages.lock().map_err(|_| Error::Closed)?;
        if self.slots.is_closed() {
            return Err(Error::Closed);
        }
        messages.push_back(message);
        slot.forget();
        drop(messages);
        self.ready.notify_one();
        Ok(())
    }

    fn close(&self) {
        let _messages = self.messages.lock();
        self.slots.close();
    }

    fn take(&self, into: &mut Vec<Message>, limit: usize) {
        if let Ok(mut messages) = self.messages.lock() {
            into.extend((0..limit).map_while(|_| messages.pop_front()));
            drop(messages);
            self.slots.add_permits(into.len());
        }
    }
}

struct Sender {
    queue: Arc<Queue>,
}

impl Drop for Sender {
    fn drop(&mut self) {
        self.queue.close();
        self.queue.ready.notify_one();
    }
}

#[derive(Clone)]
pub struct Writer(Arc<Sender>);

impl Writer {
    pub fn spawn(
        pool: PgPool,
        config: Config,
        tracker: &TaskTracker,
        cancel: CancellationToken,
    ) -> Self {
        let capacity = config.queue.max(1);
        let queue = Arc::new(Queue {
            messages: Mutex::new(VecDeque::with_capacity(capacity)),
            slots: Semaphore::new(capacity),
            ready: Notify::new(),
        });
        tracker.spawn(write_events(pool, config, queue.clone(), cancel));
        Self(Arc::new(Sender { queue }))
    }

    pub fn try_submit(&self, context: Context) -> Result<(), Error> {
        let queue = &self.0.queue;
        let slot = queue.slots.try_acquire().map_err(|error| match error {
            TryAcquireError::NoPermits => Error::Full,
            TryAcquireError::Closed => Error::Closed,
        })?;
        queue.push(Message::Event(context), slot)
    }

    pub async fn flush(&self) -> Result<(), Error> {
        let queue = &self.0.queue;
        let (ack, done) = oneshot::channel();
        let slot = queue.slots.acquire().await.map_err(|_| Error::Closed)?;
        queue.push(Message::Flush(ack), slot)?;
        done.await.map_err(|_| Error::Closed)?
    }
}

async fn write_events(pool: PgPool, config: Config, queue: Arc<Queue>, cancel: CancellationToken) {
    let limit = config.batch.max(1);
    let mut messages = Vec::with_capacity(limit);
    let mut batch = Batch::with_capacity(limit);
    let mut deadline = Instant::now();
    let mut failed = false;

    loop {
        if cancel.is_cancelled() {
            queue.close();
        }
        // Observe closure before taking so an empty result then means the queue is drained.
        let closing = queue.slots.is_closed();
        queue.take(&mut messages, limit - batch.client_id.len());
        if messages.is_empty() {
            if closing {
                batch.write(&pool).await;
                return;
            }
            tokio::select! {
                biased;
                _ = cancel.cancelled() => queue.close(),
                _ = sleep_until(deadline), if !batch.client_id.is_empty() => failed |= batch.write(&pool).await,
                _ = queue.ready.notified() => {},
            }
            continue;
        }
        for message in messages.drain(..) {
            match message {
                Message::Event(context) => {
                    if batch.client_id.is_empty() {
                        deadline = Instant::now() + config.flush;
                    }
                    batch.push(context);
                }
                Message::Flush(ack) => {
                    failed |= batch.write(&pool).await;
                    if ack
                        .send(if failed {
                            Err(Error::WriteFailed)
                        } else {
                            Ok(())
                        })
                        .is_ok()
                    {
                        failed = false;
                    }
                }
            }
        }
        if batch.client_id.len() == limit
            || (!batch.client_id.is_empty() && Instant::now() >= deadline)
        {
            failed |= batch.write(&pool).await;
        }
    }
}

struct Batch {
    client_id: Vec<Uuid>,
    site: Vec<Inline<253>>,
    ts: Vec<DateTime<Utc>>,
    ip: Vec<Option<Inline<39>>>,
    country: Vec<Option<Inline<2>>>,
    region: Vec<Option<Inline<48>>>,
    city: Vec<Option<Inline<48>>>,
    os: Vec<i16>,
    device: Vec<i16>,
    browser: Vec<i16>,
    browser_ver: Vec<Option<i16>>,
    screen_w: Vec<Option<i16>>,
    language: Vec<Option<Inline<3>>>,
    utm_term: Vec<Option<Inline<128>>>,
    utm_content: Vec<Option<Inline<128>>>,
}

impl Batch {
    fn with_capacity(capacity: usize) -> Self {
        Self {
            client_id: Vec::with_capacity(capacity),
            site: Vec::with_capacity(capacity),
            ts: Vec::with_capacity(capacity),
            ip: Vec::with_capacity(capacity),
            country: Vec::with_capacity(capacity),
            region: Vec::with_capacity(capacity),
            city: Vec::with_capacity(capacity),
            os: Vec::with_capacity(capacity),
            device: Vec::with_capacity(capacity),
            browser: Vec::with_capacity(capacity),
            browser_ver: Vec::with_capacity(capacity),
            screen_w: Vec::with_capacity(capacity),
            language: Vec::with_capacity(capacity),
            utm_term: Vec::with_capacity(capacity),
            utm_content: Vec::with_capacity(capacity),
        }
    }

    fn push(&mut self, row: Context) {
        self.client_id.push(row.client_id);
        self.site.push(row.site_ref);
        self.ts.push(row.ts);
        self.ip.push(row.ip.and_then(|ip| {
            use std::fmt::Write;
            let mut text = Inline::new("");
            write!(text, "{ip}").ok()?;
            Some(text)
        }));
        self.country.push(
            row.country
                .and_then(|code| std::str::from_utf8(&code).ok().map(Inline::new)),
        );
        self.region.push(row.region);
        self.city.push(row.city);
        self.os.push(row.os.code());
        self.device.push(row.device.code());
        self.browser.push(row.browser.code());
        self.browser_ver.push(row.browser_major);
        self.screen_w.push(row.screen_w);
        self.language.push(row.language);
        self.utm_term.push(row.utm_term);
        self.utm_content.push(row.utm_content);
    }

    async fn write(&mut self, pool: &PgPool) -> bool {
        if self.client_id.is_empty() {
            return false;
        }
        let result = sqlx::query!(
            "INSERT INTO event_context (
                client_id, site, ts, ip, country, region, city, os, device, browser, browser_ver,
                screen_w, language, utm_term, utm_content
             ) SELECT * FROM UNNEST(
                $1::uuid[], $2::text[], $3::timestamptz[], $4::text[]::inet[], $5::text[], $6::text[], $7::text[],
                $8::int2[], $9::int2[], $10::int2[], $11::int2[], $12::int2[], $13::text[], $14::text[], $15::text[]
             ) ON CONFLICT (client_id) DO NOTHING",
            self.client_id.as_slice() as _,
            self.site.as_slice() as _,
            self.ts.as_slice() as _,
            self.ip.as_slice() as _,
            self.country.as_slice() as _,
            self.region.as_slice() as _,
            self.city.as_slice() as _,
            self.os.as_slice() as _,
            self.device.as_slice() as _,
            self.browser.as_slice() as _,
            self.browser_ver.as_slice() as _,
            self.screen_w.as_slice() as _,
            self.language.as_slice() as _,
            self.utm_term.as_slice() as _,
            self.utm_content.as_slice() as _,
        ).execute(pool).await;
        if let Err(error) = &result {
            let code = error.as_database_error().and_then(|error| error.code());
            tracing::error!(rows = self.client_id.len(), sqlstate = ?code, "capture batch failed");
        }
        self.client_id.clear();
        self.site.clear();
        self.ts.clear();
        self.ip.clear();
        self.country.clear();
        self.region.clear();
        self.city.clear();
        self.os.clear();
        self.device.clear();
        self.browser.clear();
        self.browser_ver.clear();
        self.screen_w.clear();
        self.language.clear();
        self.utm_term.clear();
        self.utm_content.clear();
        result.is_err()
    }
}

pub async fn purge(pool: &PgPool, days: u32, now: DateTime<Utc>) -> Result<u64, sqlx::Error> {
    let cutoff = now
        .checked_sub_days(chrono::Days::new(days.into()))
        .unwrap_or(DateTime::<Utc>::MIN_UTC);
    let result = sqlx::query!("DELETE FROM event_context WHERE ts < $1", cutoff)
        .execute(pool)
        .await?;
    Ok(result.rows_affected())
}
