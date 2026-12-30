//! Holds that keep the wake plan active while core work runs that the agent's own work does not show: the plan is made
//! as if the agent were working, so the service and the wakelock are on, the agent is not closed for waiting on the
//! user, and the awake cap applies as to any work ([`crate::app`]).
//!
//! Only work the user started may take a hold: an install they allowed, and the rebuild of their extensions after
//! their own update or restore.

use tokio::sync::watch;

/// The holds of one app, shared by everything it starts.
#[derive(Debug, Clone, Default)]
pub struct AwakeHolds(watch::Sender<usize>);

/// One hold, released when dropped.
#[must_use]
pub struct AwakeHold(watch::Sender<usize>);

impl AwakeHolds {
    pub fn hold(&self) -> AwakeHold {
        self.0.send_modify(|n| *n += 1);
        AwakeHold(self.0.clone())
    }

    pub fn held(&self) -> bool {
        *self.0.borrow() > 0
    }

    /// The number of holds, as it changes.
    pub fn subscribe(&self) -> watch::Receiver<usize> {
        self.0.subscribe()
    }
}

impl Drop for AwakeHold {
    fn drop(&mut self) {
        self.0.send_modify(|n| *n -= 1);
    }
}
