//! Free space on the data directory's file system, and whether it is low enough that a failure is put down to it.
//! Nothing refuses to run because space is low: a caller asks only after something failed, or before recording
//! something that must not be held against the code if a full disk makes it fail.

use std::io;
use std::path::Path;
use std::sync::Arc;

/// Below this many free bytes storage is low. A start that needs new SQLite files fails with a few hundred KB free;
/// the margin covers space a failed start gives back before this is asked.
pub const LOW_BYTES: u64 = 8 << 20;

/// What a streaming write leaves free for the database, backups and the app's own writes.
pub const RESERVE_BYTES: u64 = 128 << 20;

/// Free bytes for an unprivileged user on the file system holding `path` (`statvfs`).
pub fn free_bytes(path: &Path) -> io::Result<u64> {
    let s = rustix::fs::statvfs(path)?;
    Ok(s.f_bavail.saturating_mul(s.f_frsize))
}

/// Where free space is read from: the file system, or a test's answer.
#[derive(Clone)]
pub struct DiskSpace(Arc<FreeBytes>);

/// How the free space at a path is read.
type FreeBytes = dyn Fn(&Path) -> io::Result<u64> + Send + Sync;

impl Default for DiskSpace {
    fn default() -> Self {
        Self::new(free_bytes)
    }
}

impl std::fmt::Debug for DiskSpace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DiskSpace")
    }
}

impl DiskSpace {
    pub fn new(free: impl Fn(&Path) -> io::Result<u64> + Send + Sync + 'static) -> Self {
        Self(Arc::new(free))
    }

    /// Free bytes on the file system holding `path`.
    pub fn free(&self, path: &Path) -> io::Result<u64> {
        (self.0)(path)
    }

    /// Whether the file system holding `path` has less than [`LOW_BYTES`] free. Space that cannot be read is not low.
    pub fn low(&self, path: &Path) -> bool {
        (self.0)(path).is_ok_and(|free| free < LOW_BYTES)
    }
}
