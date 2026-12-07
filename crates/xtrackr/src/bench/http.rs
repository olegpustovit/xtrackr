use std::{io::Write, ops::Range};

use anyhow::{Context, Result, ensure};
use axum::http::Uri;
use serde::Serialize;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
    task::JoinSet,
    time::timeout,
};
use uuid::Uuid;

use super::{Config, Duration, Instant, Measurement, event_id, process, report};

const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_HEADERS: usize = 8 * 1024;
const MAX_BODY: usize = 64 * 1024;

#[derive(Serialize)]
struct Event {
    id: Uuid,
    t: i64,
    n: &'static str,
    p: &'static str,
}

#[derive(Serialize)]
struct Envelope<'a> {
    site: &'a str,
    consent: bool,
    events: &'a [Event],
}

struct Client {
    stream: BufReader<TcpStream>,
    body: Vec<u8>,
    headers: Vec<u8>,
    request_head: Vec<u8>,
}

impl Client {
    async fn connect(target: &Uri) -> Result<Self> {
        let authority = target.authority().context("missing HTTP authority")?;
        let host = authority
            .host()
            .trim_start_matches('[')
            .trim_end_matches(']');
        let socket = timeout(
            TIMEOUT,
            TcpStream::connect((host, authority.port_u16().unwrap_or(80))),
        )
        .await
        .context("HTTP connect timed out")??;
        socket.set_nodelay(true)?;
        Ok(Self {
            stream: BufReader::new(socket),
            body: Vec::with_capacity(MAX_BODY),
            headers: Vec::with_capacity(MAX_HEADERS),
            request_head: format!("POST /e HTTP/1.1\r\nHost: {authority}\r\nContent-Type: text/plain\r\nConnection: keep-alive\r\n").into_bytes(),
        })
    }

    async fn send(&mut self, envelope: &Envelope<'_>) -> Result<Duration> {
        self.body.clear();
        serde_json::to_writer(&mut self.body, envelope)?;
        let head_len = self.request_head.len();
        write!(
            self.request_head,
            "Content-Length: {}\r\n\r\n",
            self.body.len()
        )?;
        let begin = Instant::now();
        timeout(TIMEOUT, self.exchange())
            .await
            .context("HTTP request timed out")??;
        self.request_head.truncate(head_len);
        Ok(begin.elapsed())
    }

    async fn exchange(&mut self) -> Result<()> {
        self.stream.get_mut().write_all(&self.request_head).await?;
        self.stream.get_mut().write_all(&self.body).await?;
        self.headers.clear();
        loop {
            let buf = self.stream.fill_buf().await?;
            ensure!(
                !buf.is_empty(),
                "connection closed before complete HTTP headers"
            );
            let consumed = buf
                .iter()
                .position(|byte| *byte == b'\n')
                .map_or(buf.len(), |i| i + 1);
            ensure!(
                self.headers.len() + consumed <= MAX_HEADERS,
                "HTTP response headers too large"
            );
            self.headers.extend_from_slice(&buf[..consumed]);
            self.stream.consume(consumed);
            if self.headers.ends_with(b"\r\n\r\n") {
                break;
            }
        }
        let len = response_length(&self.headers)?;
        self.body.resize(len, 0);
        self.stream.read_exact(&mut self.body).await?;
        Ok(())
    }
}

fn target(url: &str) -> Result<Uri> {
    let uri: Uri = url
        .parse()
        .map_err(|_| anyhow::anyhow!("invalid HTTP --url"))?;
    ensure!(
        uri.scheme_str() == Some("http")
            && uri.host().is_some_and(|host| !host.is_empty())
            && uri
                .authority()
                .is_some_and(|authority| !authority.as_str().contains('@')
                    && (authority.port().is_none() || authority.port_u16().is_some()))
            && uri.path() == "/"
            && uri.query().is_none(),
        "--url must be an http:// origin without credentials"
    );
    Ok(uri)
}

fn response_length(headers: &[u8]) -> Result<usize> {
    let mut lines = std::str::from_utf8(headers)?.split("\r\n");
    let mut status = lines
        .next()
        .context("missing HTTP status")?
        .split_ascii_whitespace();
    ensure!(
        status.next() == Some("HTTP/1.1"),
        "expected HTTP/1.1 response"
    );
    let code: u16 = status
        .next()
        .context("missing HTTP status code")?
        .parse()
        .map_err(|_| anyhow::anyhow!("invalid HTTP status code"))?;
    ensure!(code == 200, "POST /e returned HTTP {code}");
    let mut length = None;
    for line in lines.take_while(|line| !line.is_empty()) {
        let (key, value) = line.split_once(':').context("invalid HTTP header")?;
        ensure!(
            !key.eq_ignore_ascii_case("transfer-encoding"),
            "HTTP response requires Content-Length framing"
        );
        if key.eq_ignore_ascii_case("content-length") {
            let size: usize = value.trim().parse().context("invalid Content-Length")?;
            ensure!(
                size <= MAX_BODY && length.is_none(),
                "invalid HTTP response body length"
            );
            length = Some(size);
        }
    }
    length.context("HTTP response missing Content-Length")
}

async fn produce(
    mut client: Client,
    mut range: Range<usize>,
    mut samples: Vec<Duration>,
    per_request: usize,
    site: String,
    seed: u64,
    timestamp: i64,
) -> Result<Vec<Duration>> {
    let mut events = Vec::with_capacity(per_request);
    while !range.is_empty() {
        events.clear();
        events.extend(range.by_ref().take(per_request).map(|index| Event {
            id: event_id(seed, index),
            t: timestamp,
            n: "pageview",
            p: "/bench",
        }));
        samples.push(
            client
                .send(&Envelope {
                    site: &site,
                    consent: false,
                    events: &events,
                })
                .await?,
        );
    }
    Ok(samples)
}

pub(super) async fn run(
    config: &Config<'_>,
    pool: &sqlx::PgPool,
) -> Result<(Measurement, Option<serde_json::Value>)> {
    let target = target(config.url.context("missing HTTP --url")?)?;
    ensure!(
        matches!(target.host(), Some("127.0.0.1" | "[::1]" | "localhost")),
        "HTTP benchmark requires a loopback server"
    );
    let mut clients = Vec::new();
    for range in config.ranges(config.per_request) {
        let samples = Vec::with_capacity(range.len().div_ceil(config.per_request));
        clients.push((Client::connect(&target).await?, range, samples));
    }
    let mut samples = Vec::with_capacity(config.events.div_ceil(config.per_request));
    let timestamp = chrono::Utc::now().timestamp_millis();
    let mut workers = JoinSet::new();
    let server_before = config.server_pid.map(process::server).transpose()?;
    let before = process::current()?;
    let start = Instant::now();
    for (client, range, samples) in clients {
        workers.spawn(produce(
            client,
            range,
            samples,
            config.per_request,
            config.site.to_owned(),
            config.seed,
            timestamp,
        ));
    }
    while let Some(worker) = workers.join_next().await {
        samples.extend(worker??);
    }
    let committed = timeout(TIMEOUT, async {
        loop {
            let count = report::committed(pool, config).await?;
            if count as usize == config.events {
                break Ok::<_, anyhow::Error>(count);
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .context("not all HTTP events committed within 30 seconds after responses")??;
    let elapsed = start.elapsed();
    let after = process::current()?;
    let server = if let Some((pid, (started, before))) = config.server_pid.zip(server_before) {
        let (end_started, after) = process::server(pid)?;
        ensure!(
            started == end_started,
            "HTTP server PID changed during benchmark"
        );
        Some(process::report(before, after))
    } else {
        None
    };
    Ok((
        Measurement {
            elapsed,
            committed,
            samples,
            before,
            after,
        },
        server,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_http_origin() {
        assert_eq!(target("http://[::1]:8090").unwrap().port_u16(), Some(8090));
        assert!(target("http://u:p@localhost/").is_err());
        assert!(target("https://localhost/").is_err());
        assert!(target("http://localhost/?secret").is_err());
    }

    #[test]
    fn parse_http_length_and_status() {
        assert_eq!(
            response_length(b"HTTP/1.1 200 OK\r\ncontent-LENGTH: 10\r\n\r\n").unwrap(),
            10
        );
        assert!(
            response_length(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n")
                .is_err()
        );
        assert!(
            response_length(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Length: 3\r\n\r\n")
                .is_err()
        );
    }
}
