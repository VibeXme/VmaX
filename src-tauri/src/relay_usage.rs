//! Monthly byte count of media relayed through the host's own Cloudflare TURN key.
//!
//! Cloudflare Realtime TURN is free up to 1,000 GB a month. VmaX warns at
//! 800 GB and, when the host opts in, stops using Cloudflare at 900 GB.

use std::{
    path::PathBuf,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

use serde::{Deserialize, Serialize};

pub const WARN_BYTES: u64 = 800 * 1_000_000_000;
pub const PAUSE_BYTES: u64 = 900 * 1_000_000_000;

static PATH: OnceLock<PathBuf> = OnceLock::new();
static PENDING: AtomicU64 = AtomicU64::new(0);
static FILE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonthUsage {
    /// `YYYY-MM` in UTC.
    pub month: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct UsageStatus {
    pub month: String,
    pub bytes: u64,
    pub warn: bool,
    pub over_pause_limit: bool,
}

pub fn init(path: PathBuf) {
    let _ = PATH.set(path);
}

/// Counts bytes sent or received through a Cloudflare allocation. Cheap: only an atomic add.
pub fn add(cloudflare: bool, bytes: u64) {
    if cloudflare {
        PENDING.fetch_add(bytes, Ordering::Relaxed);
    }
}

fn current_month() -> String {
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() / 86_400) as i64;
    let (year, month) = civil_from_days(days);
    format!("{year:04}-{month:02}")
}

/// Howard Hinnant's days-to-civil conversion; only year and month are needed.
fn civil_from_days(days: i64) -> (i64, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month)
}

/// Adds `pending` to the saved usage, resetting it when the month changed.
fn merge(saved: Option<MonthUsage>, month: &str, pending: u64) -> MonthUsage {
    match saved {
        Some(usage) if usage.month == month => MonthUsage { month: usage.month, bytes: usage.bytes.saturating_add(pending) },
        _ => MonthUsage { month: month.to_owned(), bytes: pending },
    }
}

/// Writes pending bytes to disk and returns this month's total.
pub fn flush() -> MonthUsage {
    let _guard = FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let pending = PENDING.swap(0, Ordering::Relaxed);
    let Some(path) = PATH.get() else {
        return merge(None, &current_month(), pending);
    };
    let saved = std::fs::read(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let usage = merge(saved, &current_month(), pending);
    if pending > 0
        && let Ok(json) = serde_json::to_vec(&usage)
        && std::fs::write(path, json).is_err()
    {
        // Keep the bytes for the next flush rather than losing them.
        PENDING.fetch_add(pending, Ordering::Relaxed);
    }
    usage
}

pub fn status() -> UsageStatus {
    let usage = flush();
    UsageStatus {
        warn: usage.bytes >= WARN_BYTES,
        over_pause_limit: usage.bytes >= PAUSE_BYTES,
        month: usage.month,
        bytes: usage.bytes,
    }
}

/// True when the host asked to pause Cloudflare at 900 GB and this month reached it.
pub fn cloudflare_paused(pause_enabled: bool) -> bool {
    pause_enabled && status().over_pause_limit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn month_math_matches_the_calendar() {
        assert_eq!(civil_from_days(0), (1970, 1));
        assert_eq!(civil_from_days(20_788), (2026, 12)); // 2026-12-01
        assert_eq!(civil_from_days(20_787), (2026, 11)); // 2026-11-30
        assert_eq!(civil_from_days(11_016), (2000, 2)); // 2000-02-29
    }

    #[test]
    fn usage_accumulates_within_a_month_and_resets_on_a_new_one() {
        let saved = Some(MonthUsage { month: "2026-12".into(), bytes: 5 });
        assert_eq!(merge(saved.clone(), "2026-12", 7).bytes, 12);
        assert_eq!(merge(saved, "2027-01", 7), MonthUsage { month: "2027-01".into(), bytes: 7 });
        assert_eq!(merge(None, "2027-01", 0).bytes, 0);
    }

    #[test]
    fn thresholds_sit_under_the_free_tier() {
        assert!(WARN_BYTES < PAUSE_BYTES && PAUSE_BYTES < 1_000 * 1_000_000_000);
    }
}
