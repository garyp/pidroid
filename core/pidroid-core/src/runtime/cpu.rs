//! The thread CPU clock that the runtime's per-slice watchdog reads.
//!
//! [`ThreadCpuClock`] reads `CLOCK_THREAD_CPUTIME_ID`, so time a thread spends blocked or
//! descheduled never counts.

use std::cell::Cell;
use std::mem::MaybeUninit;
use std::time::Duration;

/// The calling thread's CPU time (`CLOCK_THREAD_CPUTIME_ID`).
#[derive(Debug, Clone, Copy, Default)]
pub struct ThreadCpuClock;

/// Consecutive failed reads on one thread after which [`ThreadCpuClock::now`] fails closed.
const CLOCK_FAILURES_TOLERATED: u32 = 3;

thread_local! {
    /// The calling thread's last good reading and its run of failed reads since.
    static CLOCK_STATE: Cell<(Duration, u32)> = const { Cell::new((Duration::ZERO, 0)) };
}

impl ThreadCpuClock {
    /// CPU time the calling thread has used so far.
    ///
    /// `clock_gettime` cannot fail for this clock on Linux or Android. Should it fail anyway,
    /// the read is logged and returns the thread's last good reading; after
    /// [`CLOCK_FAILURES_TOLERATED`] failures in a row it fails closed with
    /// [`Duration::MAX`], which trips every watchdog that measures from an earlier reading.
    pub fn now() -> Duration {
        let mut ts = MaybeUninit::<libc::timespec>::uninit();
        // SAFETY: `ts` points to writable timespec storage; the clock id is a constant.
        let rc = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, ts.as_mut_ptr()) };
        let reading = (rc == 0).then(|| {
            // SAFETY: `clock_gettime` returned 0, so it initialised `ts`.
            let ts = unsafe { ts.assume_init() };
            Duration::new(
                u64::try_from(ts.tv_sec).unwrap_or(0),
                u32::try_from(ts.tv_nsec).unwrap_or(0),
            )
        });
        Self::record(reading)
    }

    /// Folds one read into the calling thread's [`CLOCK_STATE`].
    fn record(reading: Option<Duration>) -> Duration {
        CLOCK_STATE.with(|state| {
            let (last, failures) = state.get();
            match reading {
                Some(now) => {
                    state.set((now, 0));
                    now
                }
                None => {
                    let failures = failures.saturating_add(1);
                    state.set((last, failures));
                    log::error!(
                        target: "pidroid::runtime",
                        "thread CPU clock read failed ({failures} in a row): {}",
                        std::io::Error::last_os_error()
                    );
                    if failures >= CLOCK_FAILURES_TOLERATED {
                        Duration::MAX
                    } else {
                        last
                    }
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[test]
    fn thread_clock_ignores_sleep() {
        let t = ThreadCpuClock::now();
        std::thread::sleep(Duration::from_millis(200));
        let used = ThreadCpuClock::now() - t;
        assert!(
            used < Duration::from_millis(20),
            "sleep used {used:?} of CPU"
        );
    }

    #[test]
    fn thread_clock_counts_work() {
        // Spins until the thread clock itself shows 50 ms of CPU, so host load only slows the
        // loop down. The wall-time deadline is a hang guard for a clock that never advances,
        // not a bound on CPU against wall time.
        let target = Duration::from_millis(50);
        let deadline = Instant::now() + Duration::from_secs(60);
        let t = ThreadCpuClock::now();
        let mut used = Duration::ZERO;
        while used < target {
            assert!(
                Instant::now() < deadline,
                "thread clock reached only {used:?} in 60 s of busy loop"
            );
            std::hint::spin_loop();
            used = ThreadCpuClock::now() - t;
        }
        assert!(used >= target, "busy loop reported {used:?} of CPU");
    }

    #[test]
    fn clock_failure_keeps_last_then_fails_closed() {
        // A fresh thread, so the thread-local state starts clean.
        std::thread::spawn(|| {
            let good = Duration::from_millis(7);
            assert_eq!(ThreadCpuClock::record(Some(good)), good);
            assert_eq!(ThreadCpuClock::record(None), good);
            assert_eq!(ThreadCpuClock::record(None), good);
            assert_eq!(ThreadCpuClock::record(None), Duration::MAX);
            // A good read ends the run.
            let later = Duration::from_millis(9);
            assert_eq!(ThreadCpuClock::record(Some(later)), later);
            assert_eq!(ThreadCpuClock::record(None), later);
        })
        .join()
        .unwrap();
    }
}
