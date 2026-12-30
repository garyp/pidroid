//! Free space on the data directory's file system: whether it is low enough that a failure is put down to it, and the
//! room that writes of files leave for everything else.
//!
//! Nothing refuses to run because space is low: a caller asks [`DiskSpace::low`] only after something failed, or before
//! recording something that must not be held against the code if a full disk makes it fail. A write of a file of any
//! size takes its room with [`DiskSpace::claim`], so filling the phone stops at [`RESERVE_BYTES`] and not in the middle
//! of a database's commit.

use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

/// Below this many free bytes storage is low. A start that needs new SQLite files fails with a few hundred KB free;
/// the margin covers space a failed start gives back before this is asked.
pub const LOW_BYTES: u64 = 8 << 20;

/// What a write of a file leaves free, for PiDroid's databases and its next start. Measured on a desktop: a first start,
/// which an update repeats, writes 48 MiB; one commit of the largest message (32 MiB) takes 64 MiB, in the log and then
/// in the database; and the logs of the other four databases may each reach 4 MiB. Together 128 MiB.
pub const RESERVE_BYTES: u64 = 128 << 20;

/// Free bytes for an unprivileged user on the file system holding `path` (`statvfs`).
pub fn free_bytes(path: &Path) -> io::Result<u64> {
    let s = rustix::fs::statvfs(path)?;
    Ok(s.f_bavail.saturating_mul(s.f_frsize))
}

/// Free and total bytes of a file system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Space {
    pub free: u64,
    pub total: u64,
}

impl Space {
    /// Those of the file system that holds the open `file` (`fstatvfs`).
    pub fn of(file: &std::fs::File) -> io::Result<Self> {
        let s = rustix::fs::fstatvfs(file)?;
        Ok(Self {
            free: s.f_bavail.saturating_mul(s.f_frsize),
            total: s.f_blocks.saturating_mul(s.f_frsize),
        })
    }
}

/// Where free space is read from (the file system, or a test's answer), and what is claimed of it. Clones share both.
#[derive(Clone)]
pub struct DiskSpace(Arc<Inner>);

struct Inner {
    free: Box<FreeBytes>,
    /// Bytes of the claims that are held: being written, so the file system may still count them as free.
    claimed: Mutex<u64>,
}

impl Inner {
    fn claimed(&self) -> MutexGuard<'_, u64> {
        self.claimed.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Room for a write ([`DiskSpace::claim`]), held while it runs.
#[derive(Debug)]
#[must_use = "the room is given back when this is dropped"]
pub struct Claim {
    disk: DiskSpace,
    bytes: u64,
}

impl Drop for Claim {
    fn drop(&mut self) {
        *self.disk.0.claimed() -= self.bytes;
    }
}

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
        Self(Arc::new(Inner {
            free: Box::new(free),
            claimed: Mutex::new(0),
        }))
    }

    /// Whether the file system holding `path` has less than [`LOW_BYTES`] free. Space that cannot be read is not low.
    pub fn low(&self, path: &Path) -> bool {
        (self.0.free)(path).is_ok_and(|free| free < LOW_BYTES)
    }

    /// Room for `bytes` more on the file system holding `path`; [`io::ErrorKind::StorageFull`] when that, with the other
    /// claims held now, would leave less than [`RESERVE_BYTES`]. Space that cannot be read is not full, and no bytes
    /// need no room.
    pub fn claim(&self, path: &Path, bytes: u64) -> io::Result<Claim> {
        // Held over the reading of the free space, so two claims cannot both take the last of it.
        let mut claimed = self.0.claimed();
        if bytes > 0 {
            if let Ok(free) = (self.0.free)(path) {
                let used = RESERVE_BYTES.saturating_add(*claimed);
                if free < used.saturating_add(bytes) {
                    return Err(io::ErrorKind::StorageFull.into());
                }
            }
        }
        let total = claimed.saturating_add(bytes);
        let bytes = total - *claimed;
        *claimed = total;
        Ok(Claim {
            disk: self.clone(),
            bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HERE: &str = "/tmp";

    fn with_free(free: u64) -> DiskSpace {
        DiskSpace::new(move |_| Ok(free))
    }

    #[test]
    fn a_claim_leaves_the_reserve() {
        let d = with_free(RESERVE_BYTES + 100);
        assert!(d.claim(Path::new(HERE), 100).is_ok());
        let e = d.claim(Path::new(HERE), 101).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::StorageFull);
    }

    #[test]
    fn claims_in_flight_count_together() {
        let d = with_free(RESERVE_BYTES + 100);
        let first = d.claim(Path::new(HERE), 60).unwrap();
        // A clone is the same storage.
        assert!(d.clone().claim(Path::new(HERE), 60).is_err());
        drop(first);
        assert!(d.claim(Path::new(HERE), 60).is_ok());
    }

    #[test]
    fn no_bytes_need_no_room_and_unknown_space_is_not_full() {
        assert!(with_free(0).claim(Path::new(HERE), 0).is_ok());
        let unknown = DiskSpace::new(|_| Err(io::Error::other("no answer")));
        assert!(unknown.claim(Path::new(HERE), u64::MAX).is_ok());
    }
}
