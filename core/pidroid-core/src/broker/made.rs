//! What each live tool call has created in the VFS, so that a call can take its own files away
//! again (a clone that fails cleans up after one approval) without that reaching anything it did
//! not create (design "Grants").
//!
//! The record is in memory, per task id, and ends with the call. A path leaves it when it is
//! removed or moved, or when another call writes it. Only the VFS host functions keep it: Rust
//! code that writes the VFS directly (extension checkouts, installs) does not update it.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Mutex, MutexGuard};

/// The VFS paths each live tool call has created (task id to paths).
#[derive(Default)]
pub(crate) struct Made(Mutex<HashMap<String, BTreeSet<String>>>);

impl Made {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, BTreeSet<String>>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Records that `task`'s call created `vfs`. The lock is held while `task` is looked up, so
    /// a call that ends meanwhile is forgotten after this records.
    pub(crate) fn note(&self, task: impl FnOnce() -> Option<String>, vfs: &str) {
        let mut made = self.lock();
        if let Some(task) = task() {
            made.entry(task).or_default().insert(vfs.to_owned());
        }
    }

    /// Whether `task`'s call created `vfs`.
    pub(crate) fn has(&self, task: &str, vfs: &str) -> bool {
        self.lock().get(task).is_some_and(|m| m.contains(vfs))
    }

    /// Forgets that any call created `vfs` or what is below it: it has been removed or moved,
    /// and whatever takes its place is not theirs.
    pub(crate) fn unmake(&self, vfs: &str) {
        // `0` follows `/`, so the range is every path below `vfs`.
        let (from, to) = (format!("{vfs}/"), format!("{vfs}0"));
        for made in self.lock().values_mut() {
            made.remove(vfs);
            let below: Vec<String> = made.range(from.clone()..to.clone()).cloned().collect();
            for path in below {
                made.remove(&path);
            }
        }
    }

    /// Forgets that any call but `task`'s created the file `vfs`: it changed its content.
    pub(crate) fn disown(&self, task: Option<&str>, vfs: &str) {
        for (owner, made) in self.lock().iter_mut() {
            if Some(owner.as_str()) != task {
                made.remove(vfs);
            }
        }
    }

    /// Drops the record of an ended call.
    pub(crate) fn forget(&self, task: &str) {
        self.lock().remove(task);
    }
}
