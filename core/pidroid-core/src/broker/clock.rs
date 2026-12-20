//! Wall-clock time and the local calendar day, behind a trait so tests can move time.

use std::time::{SystemTime, UNIX_EPOCH};

use time::{Date, OffsetDateTime};

pub trait Clock: Send + Sync {
    /// Milliseconds since the Unix epoch.
    fn now_ms(&self) -> u64;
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
    /// The device's UTC offset at instant `at_ms`, in seconds east of UTC: the offset of
    /// [`Clock::zone`] at that instant. An instant beyond what jiff can represent (past the
    /// year 9999) gets the offset at the last representable instant.
    fn local_offset_secs(&self, at_ms: u64) -> i32 {
        let ts = i64::try_from(at_ms)
            .ok()
            .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
            .unwrap_or(jiff::Timestamp::MAX);
        self.zone().to_offset(ts).seconds()
    }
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

    /// jiff's system zone: `TZ`, then Android's `persist.sys.timezone` property or
    /// `/etc/localtime` elsewhere. jiff caches it for five minutes, then reads the setting again,
    /// so a zone change while the app runs shows up within that time.
    fn zone(&self) -> jiff::tz::TimeZone {
        jiff::tz::TimeZone::system()
    }
}

/// Test-only: a clock that moves only when told to.
#[cfg(any(test, feature = "test-hooks"))]
#[derive(Debug, Default)]
pub struct ManualClock {
    ms: std::sync::atomic::AtomicU64,
    zone: std::sync::Mutex<Option<jiff::tz::TimeZone>>,
}

#[cfg(any(test, feature = "test-hooks"))]
impl ManualClock {
    /// A clock at `ms`, in UTC.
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

    /// Sets the zone to a fixed offset of `secs` seconds east of UTC; panics when jiff cannot
    /// represent it (beyond about 26 hours). Drives both [`Clock::zone`] and
    /// [`Clock::local_offset_secs`].
    pub fn set_offset_secs(&self, secs: i32) {
        let offset = jiff::tz::Offset::from_seconds(secs).expect("a representable UTC offset");
        *self.zone.lock().unwrap() = Some(jiff::tz::TimeZone::fixed(offset));
    }

    /// Sets the zone to the IANA zone `iana`; panics when it is unknown. Drives both
    /// [`Clock::zone`] and [`Clock::local_offset_secs`].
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

    /// UTC until [`ManualClock::set_zone`] or [`ManualClock::set_offset_secs`].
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

        fn zone(&self) -> jiff::tz::TimeZone {
            jiff::tz::TimeZone::fixed(jiff::tz::Offset::from_seconds(self.1).unwrap())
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

    #[test]
    fn offset_follows_the_zone() {
        let c = ManualClock::new(1_768_478_400_000); // 2026-01-15T12:00:00Z
        c.set_zone("America/Los_Angeles");
        assert_eq!(c.local_offset_secs(1_768_478_400_000), -8 * 3600);
        assert_eq!(c.local_offset_secs(1_784_116_800_000), -7 * 3600); // 2026-07-15T12:00:00Z
        assert_eq!(local_day(&c), "2026-01-15");
        c.set_ms(1_768_478_400_000 + 9 * 3_600_000); // 21:00Z is 13:00 PST
        assert_eq!(local_day(&c), "2026-01-15");
        c.set_ms(1_768_521_600_000 + 3_600_000); // 2026-01-16T01:00Z is 17:00 PST the 15th
        assert_eq!(local_day(&c), "2026-01-15");
        c.set_ms(1_768_521_600_000 + 9 * 3_600_000); // 2026-01-16T09:00Z is 01:00 PST the 16th
        assert_eq!(local_day(&c), "2026-01-16");
    }

    #[test]
    fn fixed_offset_drives_zone_and_offset() {
        let c = ManualClock::new(0);
        c.set_offset_secs(32_400);
        assert_eq!(c.local_offset_secs(0), 32_400);
        assert_eq!(
            c.zone().to_offset(jiff::Timestamp::UNIX_EPOCH).seconds(),
            32_400
        );
    }
}
