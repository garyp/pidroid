//! Ordering helpers for tests that run JS against host functions: wait for an event instead of
//! sleeping for as long as it usually takes, which a loaded host can exceed.

use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::FutureExt;
use pidroid_core::runtime::{json_host_fn, HostFn};
use tokio::sync::{watch, Semaphore};

/// A host function that parks every call until the test releases it, and counts the calls that
/// have arrived. It answers with its argument.
///
/// ```ignore
/// let gate = Gate::closed();
/// let host = HashMap::from([("park".to_string(), gate.host_fn())]);
/// let call = rt.call("m", "waits_on_park", "[]".into());
/// gate.entered().await; // the JS is now parked in `__host.park`
/// // ... what must happen while it is parked ...
/// gate.release();
/// ```
#[derive(Clone)]
pub struct Gate {
    entered: Arc<Semaphore>,
    open: Arc<watch::Sender<bool>>,
}

impl Gate {
    /// Parks calls until [`Gate::release`].
    pub fn closed() -> Self {
        Self {
            entered: Arc::new(Semaphore::new(0)),
            open: Arc::new(watch::channel(false).0),
        }
    }

    /// Does not park calls; only counts them, for a test that waits for JS to reach a point.
    pub fn open() -> Self {
        let gate = Self::closed();
        gate.release();
        gate
    }

    /// The host function. It counts its caller when JS calls it, before it returns a future.
    pub fn host_fn(&self) -> HostFn {
        let (entered, open) = (self.entered.clone(), self.open.clone());
        json_host_fn(move |arg: String| {
            entered.add_permits(1);
            let mut released = open.subscribe();
            async move {
                let _ = released.wait_for(|open| *open).await;
                Ok(arg)
            }
            .boxed()
        })
    }

    /// Waits for one more call to arrive: JS has run up to the host call.
    pub async fn entered(&self) {
        self.entered.acquire().await.expect("never closed").forget();
    }

    /// Lets the parked calls and every later one go on.
    pub fn release(&self) {
        self.open.send_replace(true);
    }
}

/// Repeats `probe` until it gives `Some`, and returns that. For an outcome that no event of the
/// test announces, such as a limit tripping in no command: the probe is a call that reports it.
/// Fails the test after 60 s.
pub async fn eventually<T, F, Fut>(what: &str, mut probe: F) -> T
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Option<T>>,
{
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(found) = probe().await {
            return found;
        }
        assert!(
            Instant::now() < deadline,
            "{what} did not happen within 60 s"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
