use std::{fs, mem::MaybeUninit};

use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Clone, Copy, Serialize)]
pub(super) struct Snapshot {
    cpu_user_seconds: f64,
    cpu_sys_seconds: f64,
    rss_bytes: u64,
    max_rss_bytes: u64,
}

pub(super) fn machine() -> Result<Value> {
    let cpuinfo = fs::read_to_string("/proc/cpuinfo")?;
    let cpu = cpuinfo
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(key, _)| matches!(key.trim(), "model name" | "Hardware"))
        .map(|(_, value)| value.trim());
    Ok(json!({
        "hostname": fs::read_to_string("/proc/sys/kernel/hostname")?.trim(),
        "cpu_model": cpu,
        "cores": std::thread::available_parallelism()?.get(),
        "kernel": fs::read_to_string("/proc/sys/kernel/osrelease")?.trim(),
    }))
}

pub(super) fn report(before: Snapshot, after: Snapshot) -> Value {
    json!({
        "idle": before,
        "end": after,
        "run_cpu_user_seconds": after.cpu_user_seconds - before.cpu_user_seconds,
        "run_cpu_sys_seconds": after.cpu_sys_seconds - before.cpu_sys_seconds,
    })
}

fn sysconf(name: libc::c_int) -> Result<u64> {
    // These sysconf queries take no pointers and return the platform's units.
    let value = unsafe { libc::sysconf(name) };
    ensure!(value > 0, "could not read process accounting units");
    Ok(value as u64)
}

fn rss(statm: &str, page_size: u64) -> Result<u64> {
    let pages: u64 = statm
        .split_whitespace()
        .nth(1)
        .context("missing resident pages")?
        .parse()?;
    pages.checked_mul(page_size).context("RSS overflow")
}

pub(super) fn current() -> Result<Snapshot> {
    let mut usage = MaybeUninit::<libc::rusage>::uninit();
    // getrusage initializes the struct on success.
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error()).context("getrusage");
    }
    let usage = unsafe { usage.assume_init() };
    let seconds = |value: libc::timeval| value.tv_sec as f64 + value.tv_usec as f64 / 1e6;
    Ok(Snapshot {
        cpu_user_seconds: seconds(usage.ru_utime),
        cpu_sys_seconds: seconds(usage.ru_stime),
        rss_bytes: rss(
            &fs::read_to_string("/proc/self/statm")?,
            sysconf(libc::_SC_PAGESIZE)?,
        )?,
        max_rss_bytes: usage.ru_maxrss as u64 * 1024,
    })
}

pub(super) fn server(pid: u32) -> Result<(u64, Snapshot)> {
    let path = format!("/proc/{pid}");
    let (user, sys, start) = stat(&fs::read_to_string(format!("{path}/stat"))?)?;
    let ticks = sysconf(libc::_SC_CLK_TCK)? as f64;
    let status = fs::read_to_string(format!("{path}/status"))?;
    let high_water_kib: u64 = status
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))
        .and_then(|line| line.split_whitespace().next())
        .context("missing server VmHWM")?
        .parse()?;
    Ok((
        start,
        Snapshot {
            cpu_user_seconds: user as f64 / ticks,
            cpu_sys_seconds: sys as f64 / ticks,
            rss_bytes: rss(
                &fs::read_to_string(format!("{path}/statm"))?,
                sysconf(libc::_SC_PAGESIZE)?,
            )?,
            max_rss_bytes: high_water_kib * 1024,
        },
    ))
}

fn stat(value: &str) -> Result<(u64, u64, u64)> {
    // comm can contain whitespace and closing parentheses.
    let (_, tail) = value
        .rsplit_once(')')
        .context("missing process name terminator")?;
    let mut fields = tail.split_whitespace();
    let user = fields.nth(11).context("missing utime")?.parse()?;
    let sys = fields.next().context("missing stime")?.parse()?;
    let start = fields.nth(6).context("missing starttime")?.parse()?;
    Ok((user, sys, start))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_proc_fields() {
        let line = "4 (a ) b) S 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22";
        assert_eq!(stat(line).unwrap(), (14, 15, 22));
        assert_eq!(rss("20 12 3 4", 4096).unwrap(), 49_152);
        assert!(stat("invalid").is_err());
        assert!(rss("20", 4096).is_err());
    }
}
