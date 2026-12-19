//! Wall-clock time and the local calendar day, behind a trait so tests can move time.

use std::sync::Once;
use std::time::{SystemTime, UNIX_EPOCH};

use time::{Date, OffsetDateTime};

pub trait Clock: Send + Sync {
    /// Milliseconds since the Unix epoch.
    fn now_ms(&self) -> u64;
    /// The device's UTC offset at instant `at_ms`, in seconds east of UTC.
    fn local_offset_secs(&self, at_ms: u64) -> i32;
    /// Milliseconds on a clock that never jumps (wall-clock changes do not move it), for
    /// measuring durations such as the awake cap's window. The default is [`Clock::now_ms`]
    /// (a test clock moves both together).
    fn monotonic_ms(&self) -> u64 {
        self.now_ms()
    }
    /// The device's time zone. The default is the system zone, or UTC when it cannot be read.
    fn zone(&self) -> jiff::tz::TimeZone {
        jiff::tz::TimeZone::system()
    }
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

    /// Since the first call in this process (`Instant`: `CLOCK_MONOTONIC`, which on Linux and
    /// Android does not count suspended time; the awake cap counts only time the process is
    /// kept awake anyway).
    fn monotonic_ms(&self) -> u64 {
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        let start = *START.get_or_init(std::time::Instant::now);
        u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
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
#[cfg(any(test, feature = "test-hooks"))]
#[derive(Debug, Default)]
pub struct ManualClock {
    ms: std::sync::atomic::AtomicU64,
    offset: std::sync::atomic::AtomicI32,
    zone: std::sync::Mutex<Option<jiff::tz::TimeZone>>,
}

#[cfg(any(test, feature = "test-hooks"))]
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

    /// Sets the zone [`Clock::zone`] reports to the IANA zone `iana`; panics when it is unknown.
    /// It does not change [`Clock::local_offset_secs`].
    pub fn set_zone(&self, iana: &str) {
        let tz = jiff::tz::TimeZone::get(iana).expect("a known IANA zone");
        *self.zone.lock().unwrap() = Some(tz);
    }
}

#[cfg(any(test, feature = "test-hooks"))]
impl Clock for ManualClock {
    fn now_ms(&self) -> u64 {
        self.ms.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn local_offset_secs(&self, _at_ms: u64) -> i32 {
        self.offset.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// UTC until [`ManualClock::set_zone`].
    fn zone(&self) -> jiff::tz::TimeZone {
        self.zone
            .lock()
            .unwrap()
            .clone()
            .unwrap_or(jiff::tz::TimeZone::UTC)
    }
}

/// The local calendar date (`"YYYY-MM-DD"`) of `now_ms + 1000 × local_offset_secs(now_ms)`.
/// Instants past `time`'s range (beyond year 9999) give its last day.
pub fn local_day(clock: &dyn Clock) -> String {
    let now = clock.now_ms();
    let local_secs =
        i64::try_from(now / 1000).unwrap_or(i64::MAX) + i64::from(clock.local_offset_secs(now));
    let date = OffsetDateTime::from_unix_timestamp(local_secs).map_or(Date::MAX, |t| t.date());
    let (y, m, d) = date.to_calendar_date();
    format!("{y:04}-{:02}-{d:02}", u8::from(m))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct At(u64, i32);

    impl Clock for At {
        fn now_ms(&self) -> u64 {
            self.0
        }

        fn local_offset_secs(&self, _at_ms: u64) -> i32 {
            self.1
        }
    }

    #[test]
    fn local_day_calendar_edges() {
        assert_eq!(local_day(&At(0, 0)), "1970-01-01");
        assert_eq!(local_day(&At(0, -1)), "1969-12-31");
        assert_eq!(local_day(&At(999, -1)), "1969-12-31");
        assert_eq!(local_day(&At(951_782_400_000, 0)), "2000-02-29");
        assert_eq!(local_day(&At(4_107_542_399_999, 0)), "2100-02-28");
        assert_eq!(local_day(&At(4_107_542_400_000, 0)), "2100-03-01");
        assert_eq!(local_day(&At(u64::MAX, 50_400)), "9999-12-31");
    }
}
