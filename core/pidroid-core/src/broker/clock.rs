//! Wall-clock time and the local calendar day, behind a trait so tests can move time.

use std::sync::Once;
use std::time::{SystemTime, UNIX_EPOCH};

pub trait Clock: Send + Sync {
    /// Milliseconds since the Unix epoch.
    fn now_ms(&self) -> u64;
    /// The device's UTC offset at instant `at_ms`, in seconds east of UTC.
    fn local_offset_secs(&self, at_ms: u64) -> i32;
}

extern "C" {
    // POSIX; glibc and bionic both have it, but the `libc` crate does not bind it.
    fn tzset();
}

/// The system clock and the system time zone.
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
    }

    fn local_offset_secs(&self, at_ms: u64) -> i32 {
        static TZSET: Once = Once::new();
        // SAFETY: `tzset` takes no arguments; `Once` keeps it from racing itself.
        TZSET.call_once(|| unsafe { tzset() });
        let t = libc::time_t::try_from(at_ms / 1000).unwrap_or(libc::time_t::MAX);
        // SAFETY: `tm` is plain data, so all-zero is valid; `localtime_r` writes only into it.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: both pointers are valid for the call; `localtime_r` is the reentrant form.
        if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
            return 0;
        }
        i32::try_from(tm.tm_gmtoff).unwrap_or(0)
    }
}

/// Test-only: a clock that moves only when told to.
#[cfg(feature = "test-hooks")]
#[derive(Debug, Default)]
pub struct ManualClock {
    ms: std::sync::atomic::AtomicU64,
    offset: std::sync::atomic::AtomicI32,
}

#[cfg(feature = "test-hooks")]
impl ManualClock {
    /// A clock at `ms`, with offset 0 (UTC).
    pub fn new(ms: u64) -> Self {
        let c = Self::default();
        c.set_ms(ms);
        c
    }

    pub fn set_ms(&self, ms: u64) {
        self.ms.store(ms, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn advance_ms(&self, by: u64) {
        self.ms.fetch_add(by, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn set_offset_secs(&self, secs: i32) {
        self.offset.store(secs, std::sync::atomic::Ordering::SeqCst);
    }
}

#[cfg(feature = "test-hooks")]
impl Clock for ManualClock {
    fn now_ms(&self) -> u64 {
        self.ms.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn local_offset_secs(&self, _at_ms: u64) -> i32 {
        self.offset.load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// The local calendar date (`"YYYY-MM-DD"`) of `now_ms + 1000 × local_offset_secs(now_ms)`.
pub fn local_day(clock: &dyn Clock) -> String {
    let now = clock.now_ms();
    let local_ms =
        i64::try_from(now).unwrap_or(i64::MAX) + 1000 * i64::from(clock.local_offset_secs(now));
    let (y, m, d) = civil_from_days(local_ms.div_euclid(86_400_000));
    format!("{y:04}-{m:02}-{d:02}")
}

/// Howard Hinnant's `civil_from_days`: days since 1970-01-01 to a proleptic Gregorian date.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}
