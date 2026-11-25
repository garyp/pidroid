//! CPU accounting for one runtime: the thread CPU clock and the cumulative budget.
//!
//! [`ThreadCpuClock`] reads `CLOCK_THREAD_CPUTIME_ID`, so time a thread spends blocked or
//! descheduled never counts. [`CpuAccount`] is the runtime's leaky bucket (ruling S1): the
//! actor thread's CPU (charged by the interrupt handler) and the CPU of every SQLite or VFS
//! blocking closure run for the runtime's host calls (charged through
//! [`CpuAccount::charged`], ruling R-c) fill it; it drains at `cpu_window_budget / cpu_window`
//! per wall second and trips once its level exceeds `cpu_window_budget`. Egress I/O is not
//! charged.

use std::cell::Cell;
use std::mem::MaybeUninit;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::RuntimeLimits;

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

struct Bucket {
    level: Duration,
    last: Instant,
    /// Latched by the first overflow: the runtime is discarded, so it never un-trips.
    tripped: bool,
}

/// A runtime's cumulative CPU budget, shared by the actor's interrupt handler and the
/// blocking closures of its host functions. Each runtime gets a fresh one.
#[derive(Clone)]
pub struct CpuAccount {
    bucket: Arc<Mutex<Bucket>>,
    budget: Duration,
    window: Duration,
}

impl CpuAccount {
    /// An empty bucket of `limits.cpu_window_budget`, draining over `limits.cpu_window`.
    pub fn new(limits: &RuntimeLimits) -> Self {
        Self {
            bucket: Arc::new(Mutex::new(Bucket {
                level: Duration::ZERO,
                last: Instant::now(),
                tripped: false,
            })),
            budget: limits.cpu_window_budget,
            window: limits.cpu_window,
        }
    }

    /// Drains the bucket for the wall time since the last charge, adds `cpu`, and returns
    /// whether the level now exceeds the budget (or ever did).
    pub fn charge(&self, cpu: Duration) -> bool {
        self.charge_at(cpu, Instant::now())
    }

    fn charge_at(&self, cpu: Duration, now: Instant) -> bool {
        let mut b = self.bucket.lock().unwrap_or_else(|e| e.into_inner());
        let elapsed = now.saturating_duration_since(b.last);
        b.last = b.last.max(now);
        b.level = b
            .level
            .saturating_sub(self.drained(elapsed))
            .saturating_add(cpu);
        if b.level > self.budget {
            b.tripped = true;
        }
        b.tripped
    }

    /// `elapsed × budget / window`.
    fn drained(&self, elapsed: Duration) -> Duration {
        let window = self.window.as_nanos().max(1);
        let ns = elapsed.as_nanos().saturating_mul(self.budget.as_nanos()) / window;
        Duration::from_nanos(u64::try_from(ns).unwrap_or(u64::MAX))
    }

    /// Runs `f` and charges the CPU it used, measured with [`ThreadCpuClock`] on the calling
    /// thread. Wrap every blocking closure run for the runtime's host calls (ruling R-c); the
    /// actor sees an overflow at its next interrupt check or slice start.
    /// `f` is charged even if it panics.
    pub fn charged<T>(&self, f: impl FnOnce() -> T) -> T {
        /// Charges on drop, so an unwinding closure is charged too.
        struct Charge<'a> {
            account: &'a CpuAccount,
            t0: Duration,
        }
        impl Drop for Charge<'_> {
            fn drop(&mut self) {
                self.account
                    .charge(ThreadCpuClock::now().saturating_sub(self.t0));
            }
        }
        let _charge = Charge {
            account: self,
            t0: ThreadCpuClock::now(),
        };
        f()
    }

    /// [`tokio::task::spawn_blocking`] of `f` inside [`CpuAccount::charged`].
    pub fn spawn_blocking<T: Send + 'static>(
        &self,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> tokio::task::JoinHandle<T> {
        let cpu = self.clone();
        tokio::task::spawn_blocking(move || cpu.charged(f))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spin_for(d: Duration) {
        let t = Instant::now();
        while t.elapsed() < d {
            std::hint::spin_loop();
        }
    }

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
        let t = ThreadCpuClock::now();
        spin_for(Duration::from_millis(200));
        let used = ThreadCpuClock::now() - t;
        assert!(
            (Duration::from_millis(150)..=Duration::from_millis(250)).contains(&used),
            "200 ms busy loop used {used:?} of CPU"
        );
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

    #[test]
    fn charged_counts_a_panicking_closure() {
        let limits = RuntimeLimits {
            cpu_window_budget: Duration::from_millis(50),
            ..RuntimeLimits::default()
        };
        let acct = CpuAccount::new(&limits);
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            acct.charged(|| {
                spin_for(Duration::from_millis(100));
                panic!("deliberate");
            })
        }));
        assert!(res.is_err());
        assert!(
            acct.charge(Duration::ZERO),
            "the panicking closure was not charged"
        );
    }

    #[test]
    fn bucket_drains_and_trips() {
        let limits = RuntimeLimits {
            cpu_window: Duration::from_secs(2),
            cpu_window_budget: Duration::from_millis(500),
            ..RuntimeLimits::default()
        };
        let acct = CpuAccount::new(&limits);
        let t0 = acct.bucket.lock().unwrap().last;
        assert!(!acct.charge_at(Duration::from_millis(400), t0));
        // 1 s drains 250 ms: 400 - 250 + 300 = 450 ms.
        let t1 = t0 + Duration::from_secs(1);
        assert!(!acct.charge_at(Duration::from_millis(300), t1));
        assert_eq!(
            acct.bucket.lock().unwrap().level,
            Duration::from_millis(450)
        );
        assert!(acct.charge_at(Duration::from_millis(100), t1));
    }
}
