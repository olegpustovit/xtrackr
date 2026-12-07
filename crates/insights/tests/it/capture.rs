use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    hint::black_box,
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use sqlx::PgPool;
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use uuid::Uuid;
use xtrackr_insights::{
    capture::{self, Config, Context, Error, Writer},
    geo::Geo,
    settings::IpMode,
    ua,
};

struct Counting;
thread_local! { static COUNT: Cell<Option<usize>> = const { Cell::new(None) }; }

// SAFETY: Allocation operations are forwarded to System with their original arguments.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        // SAFETY: The caller guarantees a valid layout.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: The caller guarantees the pointer and layout match the allocation.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count();
        // SAFETY: The caller guarantees a valid allocation and size.
        unsafe { System.realloc(ptr, layout, size) }
    }
}

fn count() {
    let _ = COUNT.try_with(|count| {
        if let Some(value) = count.get() {
            count.set(Some(value + 1));
        }
    });
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const CHROME: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

fn geo() -> Geo {
    // SAFETY: The checked-in synthetic test fixture stays immutable during the tests.
    unsafe { Geo::open(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/it/city.mmdb")) }.unwrap()
}

fn context(id: u128, ts: DateTime<Utc>, mode: IpMode, consent: bool, geo: Option<&Geo>) -> Context {
    capture::build(
        Uuid::from_u128(id),
        "example.com",
        ts,
        black_box(CHROME),
        "EN-US,en;q=0.9",
        Some([203, 0, 113, 7].into()),
        mode,
        consent,
        Some(1200),
        Some("analytics"),
        Some("footer"),
        geo,
    )
}

#[test]
fn language_uses_first_primary_subtag() {
    for (header, expected) in [
        (" EN-US,en;q=0.9", Some("en")),
        ("FIL;q=0.8", Some("fil")),
        ("zh-Hant-TW", Some("zh")),
        ("*,en", None),
        ("", None),
        ("en1", None),
        ("English", None),
    ] {
        assert_eq!(
            capture::language(header).as_ref().map(|tag| tag.as_str()),
            expected
        );
    }
}

#[test]
fn geo_and_consent() {
    let geo = geo();
    assert_eq!(
        capture::Inline::<48>::new("prefix\0suffix").as_str(),
        "prefix"
    );
    assert!(geo.lookup([1, 0, 0, 1].into()).is_none());
    let ts = DateTime::UNIX_EPOCH;
    for (mode, consent, expected) in [
        (IpMode::Full, false, None),
        (IpMode::Off, true, None),
        (IpMode::Truncated, true, Some([203, 0, 113, 0].into())),
        (IpMode::Full, true, Some([203, 0, 113, 7].into())),
    ] {
        let row = context(1, ts, mode, consent, Some(&geo));
        assert_eq!(row.ip, expected);
        assert_eq!(row.country, Some(*b"US"));
        assert_eq!(row.region.unwrap().as_str(), "California");
        assert_eq!(row.city.unwrap().as_str(), "a".repeat(47));
    }
}

#[sqlx::test(migrations = false)]
async fn writes_batches_deduplicates_drains_and_purges(pool: PgPool) {
    super::migrate(&pool).await;
    let tracker = TaskTracker::new();
    let cancel = CancellationToken::new();
    let writer = Writer::spawn(
        pool.clone(),
        Config {
            queue: 2,
            batch: 2,
            flush: Duration::from_secs(60),
        },
        &tracker,
        cancel.clone(),
    );
    let now = DateTime::UNIX_EPOCH + chrono::TimeDelta::days(10);
    let geo = geo();
    writer
        .try_submit(context(1, now, IpMode::Truncated, true, Some(&geo)))
        .unwrap();
    writer
        .try_submit(context(2, now, IpMode::Full, false, None))
        .unwrap();
    assert_eq!(
        writer.try_submit(context(3, now, IpMode::Full, true, None)),
        Err(Error::Full)
    );
    writer.flush().await.unwrap();
    writer
        .try_submit(context(1, now, IpMode::Full, true, None))
        .unwrap();
    writer
        .try_submit(context(3, DateTime::UNIX_EPOCH, IpMode::Full, true, None))
        .unwrap();
    cancel.cancel();
    tracker.close();
    tokio::time::timeout(Duration::from_secs(2), tracker.wait())
        .await
        .unwrap();
    assert_eq!(writer.flush().await, Err(Error::Closed));

    let rows = sqlx::query_as::<_, (Uuid, String, Option<String>, Option<String>, Option<String>, Option<i16>, i16, Option<i16>, Option<String>, Option<String>, Option<String>)>(
        "SELECT client_id, site, host(ip), country, region, browser_ver, browser, screen_w, language, utm_term, utm_content FROM event_context ORDER BY client_id",
    ).fetch_all(&pool).await.unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows[0],
        (
            Uuid::from_u128(1),
            "example.com".into(),
            Some("203.0.113.0".into()),
            Some("US".into()),
            Some("California".into()),
            Some(131),
            ua::Browser::Chrome.code(),
            Some(1200),
            Some("en".into()),
            Some("analytics".into()),
            Some("footer".into())
        )
    );
    assert_eq!(rows[1].2, None);
    assert_eq!(rows[2].2.as_deref(), Some("203.0.113.7"));
    assert_eq!(capture::purge(&pool, 10, now).await.unwrap(), 0);
    assert_eq!(capture::purge(&pool, 9, now).await.unwrap(), 1);
}

#[sqlx::test(migrations = false)]
async fn build_and_submit_do_not_allocate(pool: PgPool) {
    super::migrate(&pool).await;
    let tracker = TaskTracker::new();
    let cancel = CancellationToken::new();
    let writer = Writer::spawn(
        pool,
        Config {
            queue: 64,
            batch: 64,
            flush: Duration::from_secs(60),
        },
        &tracker,
        cancel.clone(),
    );
    let geo = geo();
    let ts = DateTime::UNIX_EPOCH;
    writer
        .try_submit(context(0, ts, IpMode::Full, true, Some(&geo)))
        .unwrap();
    writer.flush().await.unwrap();
    for burst in 0..4 {
        COUNT.set(Some(0));
        for id in 1..=64 {
            writer
                .try_submit(context(burst * 64 + id, ts, IpMode::Full, true, Some(&geo)))
                .unwrap();
        }
        assert_eq!(COUNT.replace(None), Some(0));
        writer.flush().await.unwrap();
    }
    cancel.cancel();
    tracker.close();
    tracker.wait().await;
}

#[test]
fn capture_microbenchmark() {
    const ITERATIONS: u32 = 40_000;
    let ts = DateTime::UNIX_EPOCH;
    let started = Instant::now();
    for _ in 0..ITERATIONS {
        black_box(context(1, ts, IpMode::Truncated, true, None));
    }
    let build_ns = started.elapsed().as_nanos() / u128::from(ITERATIONS);
    let started = Instant::now();
    for _ in 0..ITERATIONS {
        black_box(ua::parse(black_box(CHROME)));
    }
    let ua_ns = started.elapsed().as_nanos() / u128::from(ITERATIONS);
    println!("build {build_ns} ns; ua::parse {ua_ns} ns");
}

#[test]
fn classifies_user_agents() {
    use ua::{Browser, Device, Os};
    let cases = [
        (
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
            Os::Windows,
            Device::Desktop,
            Browser::Chrome,
            Some(131),
        ),
        (
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.2903.51",
            Os::Windows,
            Device::Desktop,
            Browser::Edge,
            Some(131),
        ),
        (
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:133.0) Gecko/20100101 Firefox/133.0",
            Os::Windows,
            Device::Desktop,
            Browser::Firefox,
            Some(133),
        ),
        (
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Safari/605.1.15",
            Os::MacOs,
            Device::Desktop,
            Browser::Safari,
            Some(18),
        ),
        (
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
            Os::MacOs,
            Device::Desktop,
            Browser::Chrome,
            Some(131),
        ),
        (
            "Mozilla/5.0 (X11; Linux x86_64; rv:132.0) Gecko/20100101 Firefox/132.0",
            Os::Linux,
            Device::Desktop,
            Browser::Firefox,
            Some(132),
        ),
        (
            "Mozilla/5.0 (X11; CrOS x86_64 16033.43.0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
            Os::ChromeOs,
            Device::Desktop,
            Browser::Chrome,
            Some(131),
        ),
        (
            "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1",
            Os::Ios,
            Device::Mobile,
            Browser::Safari,
            Some(18),
        ),
        (
            "Mozilla/5.0 (iPad; CPU OS 16_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/16.6 Mobile/15E148 Safari/604.1",
            Os::Ios,
            Device::Tablet,
            Browser::Safari,
            Some(16),
        ),
        (
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1",
            Os::Ios,
            Device::Tablet,
            Browser::Safari,
            Some(17),
        ),
        (
            "Mozilla/5.0 (iPhone; CPU iPhone OS 17_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/128.0.6613.98 Mobile/15E148 Safari/604.1",
            Os::Ios,
            Device::Mobile,
            Browser::Chrome,
            Some(128),
        ),
        (
            "Mozilla/5.0 (iPhone; CPU iPhone OS 17_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) FxiOS/129.0 Mobile/15E148 Safari/605.1.15",
            Os::Ios,
            Device::Mobile,
            Browser::Firefox,
            Some(129),
        ),
        (
            "Mozilla/5.0 (iPhone; CPU iPhone OS 17_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) EdgiOS/128.2739.67 Mobile/15E148 Safari/605.1.15",
            Os::Ios,
            Device::Mobile,
            Browser::Edge,
            Some(128),
        ),
        (
            "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36",
            Os::Android,
            Device::Mobile,
            Browser::Chrome,
            Some(131),
        ),
        (
            "Mozilla/5.0 (Linux; Android 13; SM-X700) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36",
            Os::Android,
            Device::Tablet,
            Browser::Chrome,
            Some(126),
        ),
        (
            "Mozilla/5.0 (Android 14; Mobile; rv:133.0) Gecko/133.0 Firefox/133.0",
            Os::Android,
            Device::Mobile,
            Browser::Firefox,
            Some(133),
        ),
        (
            "Mozilla/5.0 (Linux; Android 14; SAMSUNG SM-S921B) AppleWebKit/537.36 (KHTML, like Gecko) SamsungBrowser/26.0 Chrome/122.0.6261.119 Mobile Safari/537.36",
            Os::Android,
            Device::Mobile,
            Browser::SamsungInternet,
            Some(26),
        ),
        (
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 OPR/116.0.0.0",
            Os::Windows,
            Device::Desktop,
            Browser::Opera,
            Some(116),
        ),
        (
            "Mozilla/5.0 (Linux; Android 14; Pixel 8 Build/AP2A.240905.003; wv) AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/130.0.6723.73 Mobile Safari/537.36",
            Os::Android,
            Device::Mobile,
            Browser::InApp,
            None,
        ),
        (
            "Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148 [FBAN/FBIOS;FBAV/469.0.0.39.75;]",
            Os::Ios,
            Device::Mobile,
            Browser::InApp,
            None,
        ),
        (
            "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)",
            Os::Other,
            Device::Bot,
            Browser::Other,
            None,
        ),
        (
            "Mozilla/5.0 (compatible; bingbot/2.0; +http://www.bing.com/bingbot.htm)",
            Os::Other,
            Device::Bot,
            Browser::Other,
            None,
        ),
        (
            "Mozilla/5.0 (compatible; Yahoo! Slurp; http://help.yahoo.com/help/us/ysearch/slurp)",
            Os::Other,
            Device::Bot,
            Browser::Other,
            None,
        ),
        (
            "facebookexternalhit/1.1 (+http://www.facebook.com/externalhit_uatext.php)",
            Os::Other,
            Device::Bot,
            Browser::Other,
            None,
        ),
        (
            "Mozilla/5.0 (Windows NT 6.1; Trident/7.0; rv:11.0) like Gecko",
            Os::Windows,
            Device::Desktop,
            Browser::Other,
            None,
        ),
        ("", Os::Other, Device::Desktop, Browser::Other, None),
    ];
    for (input, os, device, browser, browser_major) in cases {
        assert_eq!(
            ua::parse(input),
            ua::Ua {
                os,
                device,
                browser,
                browser_major
            },
            "{input}"
        );
    }
}
