//! The thread CPU clock that the runtime's per-slice watchdog reads.
//!
//! [`ThreadCpuClock`] reads `CLOCK_THREAD_CPUTIME_ID`, so time a thread spends blocked or
//! descheduled never counts.

use std::mem::MaybeUninit;
use std::time::Duration;

/// The calling thread's CPU time (`CLOCK_THREAD_CPUTIME_ID`).
#[derive(Debug, Clone, Copy, Default)]
pub struct ThreadCpuClock;

impl ThreadCpuClock {
    /// CPU time the calling thread has used so far, or `None` (logged) if the clock cannot be
    /// read. `clock_gettime` cannot fail for this clock on Linux or Android; should it fail
    /// anyway, callers fail closed (the runtime's watchdog trips at once).
    pub fn now() -> Option<Duration> {
        let mut ts = MaybeUninit::<libc::timespec>::uninit();
        // SAFETY: `ts` points to writable timespec storage; the clock id is a constant.
        let rc = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, ts.as_mut_ptr()) };
        if rc != 0 {
            log::error!(
                target: "pidroid::runtime",
                "thread CPU clock read failed: {}",
                std::io::Error::last_os_error()
            );
            return None;
        }
        // SAFETY: `clock_gettime` returned 0, so it initialised `ts`.
        let ts = unsafe { ts.assume_init() };
        Some(Duration::new(
            u64::try_from(ts.tv_sec).unwrap_or(0),
            u32::try_from(ts.tv_nsec).unwrap_or(0),
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[test]
    fn thread_clock_ignores_sleep() {
        let t = ThreadCpuClock::now().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let used = ThreadCpuClock::now().unwrap() - t;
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
        let t = ThreadCpuClock::now().unwrap();
        let mut used = Duration::ZERO;
        while used < target {
            assert!(
                Instant::now() < deadline,
                "thread clock reached only {used:?} in 60 s of busy loop"
            );
            std::hint::spin_loop();
            used = ThreadCpuClock::now().unwrap() - t;
        }
        assert!(used >= target, "busy loop reported {used:?} of CPU");
    }
}
