//! Git packs and objects on disk, in bounded memory.
//!
//! [`receive`] takes the answer to a `git-upload-pack` request, writes its pack and indexes it; [`Store`] reads objects
//! from packs and loose files; [`hash_file`] names a file as git does and can store it. All of them work through 64 KiB
//! buffers. What has to be kept while deltas are resolved stays within [`Limits`]; what is over goes to disk.
//!
//! Everything read here may come from a hostile server. Sizes a pack declares are checked against what arrives and
//! never decide an allocation, and nothing recurses over deltas.
//!
//! Every function blocks: call it from a thread that may.
#![forbid(unsafe_code)]

mod delta;
mod entry;
mod files;
mod hash;
mod index;
mod receive;
mod spill;
mod store;
mod stream;
mod table;
mod zlib;

use std::io;
use std::path::Path;

pub use gix_hash::ObjectId as Oid;
pub use hash::hash_file;
pub use receive::{receive, Received};
pub use store::Store;

/// The size of every buffer data passes through.
pub const CHUNK: usize = 64 * 1024;

/// How much one job may hold. The defaults are the ones to use; tests lower them.
#[derive(Clone, Debug)]
pub struct Limits {
    /// Bytes of object contents in memory, all together.
    pub held: usize,
    /// The largest object kept in memory.
    pub in_memory: usize,
    /// Rows of the object table in memory; a longer table is a file.
    pub table: usize,
    /// Bytes of storage that stay free.
    pub reserve: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            held: 32 << 20,
            in_memory: 1 << 20,
            table: 1_000_000,
            reserve: 32 << 20,
        }
    }
}

/// What a job is doing, with what `done` and `total` count.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Phase {
    /// Bytes of the pack. The total is unknown.
    Receiving,
    /// Deltas.
    Resolving,
    /// Objects.
    Indexing,
    /// Bytes of the file.
    Hashing,
    /// Bytes of the file, compressed after it was hashed.
    Storing,
}

/// How a caller follows and stops a job.
///
/// The methods are called often (once a chunk or an object), so they must be quick; a caller that shows progress
/// chooses how often.
pub trait Watch: Sync {
    /// Whether the job should end with [`Error::Stopped`].
    fn stopped(&self) -> bool;
    fn progress(&self, phase: Phase, done: u64, total: Option<u64>);
    /// One line of the server's own progress text, such as `Counting objects: 50% (1/2)`.
    fn message(&self, _line: &str) {}
    /// Bytes that can still be written to the file system `path` is on.
    fn free_space(&self, path: &Path) -> io::Result<u64> {
        let s = rustix::fs::statvfs(path)?;
        Ok(s.f_bavail.saturating_mul(s.f_frsize))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Commit = 1,
    Tree = 2,
    Blob = 3,
    Tag = 4,
}

impl Kind {
    /// The name git writes in an object's header.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Commit => "commit",
            Kind::Tree => "tree",
            Kind::Blob => "blob",
            Kind::Tag => "tag",
        }
    }

    fn from_name(name: &[u8]) -> Option<Kind> {
        [Kind::Commit, Kind::Tree, Kind::Blob, Kind::Tag]
            .into_iter()
            .find(|k| k.name().as_bytes() == name)
    }

    fn from_pack(n: u8) -> Option<Kind> {
        Some(match n {
            1 => Kind::Commit,
            2 => Kind::Tree,
            3 => Kind::Blob,
            4 => Kind::Tag,
            _ => return None,
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Storage is full, or would go below [`Limits::reserve`]. `needed` is known only when the whole size is.
    #[error("storage is full: {free} bytes are free")]
    Full { needed: Option<u64>, free: u64 },
    #[error("stopped")]
    Stopped,
    /// The object is larger than the caller takes.
    #[error("the object is {size} bytes, which is too large to read whole")]
    TooLarge { size: u64 },
    #[error("object {0} is not in the repository")]
    Missing(Oid),
    /// The data is not what git writes.
    #[error("{0}")]
    Bad(&'static str),
    /// The server's own error message.
    #[error("the server reported: {0}")]
    Remote(String),
    #[error(transparent)]
    Io(io::Error),
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            // `Job::finish` puts in what is free.
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Error::Full {
                needed: None,
                free: 0,
            },
            _ => Error::Io(e),
        }
    }
}

type Result<T, E = Error> = std::result::Result<T, E>;
