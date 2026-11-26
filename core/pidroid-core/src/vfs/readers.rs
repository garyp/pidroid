//! The VFS handle table: binary readers and watches ([`super::watch`]), sharing one cap of
//! [`MAX_VFS_HANDLES`]. A reader holds its open [`File`], so it keeps reading the file it opened
//! even after its path is renamed or replaced. A `/shared` reader holds the whole file, read at
//! open (at most [`MAX_SHARED_READ`](super::shared::MAX_SHARED_READ) bytes).

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::os::unix::fs::FileExt;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{json, Value};

use super::ops::open_nofollow;
use super::watch::Watch;
use super::{file_info, parse_args, shared, FsError, IdArgs, PathArgs, Vfs, MAX_VFS_HANDLES};
use crate::boundary::Bufs;
use crate::broker::capability::FsOp;
use crate::host_args::safe_uint;
use crate::runtime::MAX_CALL_BYTES;

/// Most bytes one `vfs_reader_read` returns (a longer request is clamped: a short read). Files
/// are read whole only through readers.
const MAX_READ_CHUNK: u64 = MAX_CALL_BYTES as u64;

/// An open regular file and the VFS path it was opened at.
pub(crate) struct Reader {
    content: Content,
    vfs: String,
}

/// What a reader reads.
#[derive(Clone)]
enum Content {
    File(Arc<File>),
    /// A `/shared` file's bytes and mtime.
    Memory(Arc<Vec<u8>>, u64),
}

pub(crate) enum Handle {
    Reader(Reader),
    Watch(Arc<Watch>),
}

#[derive(Default)]
pub(crate) struct Handles {
    next: u64,
    pub(super) map: HashMap<u64, Handle>,
    /// Snapshot entries held by all watches together (at most `MAX_WATCH_ENTRIES`).
    pub(super) watch_entries: usize,
    /// Bytes held by all in-memory (`/shared`) readers together (at most
    /// [`MAX_SHARED_READER_BYTES`]).
    shared_bytes: u64,
}

/// The most bytes all `/shared` readers together may hold.
pub const MAX_SHARED_READER_BYTES: u64 = 64 << 20;

impl Handles {
    /// Adds `h` and returns its id; at the cap, `invalid` with `LimitExceeded`.
    pub(crate) fn insert(&mut self, h: Handle) -> Result<u64, FsError> {
        if self.map.len() >= MAX_VFS_HANDLES {
            return Err(FsError::invalid(format!(
                "LimitExceeded: at most {MAX_VFS_HANDLES} VFS handles may be open"
            )));
        }
        self.next += 1;
        self.map.insert(self.next, h);
        Ok(self.next)
    }

    /// Whether one more in-memory reader of `bytes` fits: `invalid` with `LimitExceeded` at the
    /// handle cap or past [`MAX_SHARED_READER_BYTES`].
    fn memory_room(&self, bytes: u64) -> Result<(), FsError> {
        if self.map.len() >= MAX_VFS_HANDLES {
            return Err(FsError::invalid(format!(
                "LimitExceeded: at most {MAX_VFS_HANDLES} VFS handles may be open"
            )));
        }
        if self.shared_bytes.saturating_add(bytes) > MAX_SHARED_READER_BYTES {
            return Err(FsError::invalid(format!(
                "LimitExceeded: open /shared readers may hold at most \
                 {MAX_SHARED_READER_BYTES} bytes together"
            )));
        }
        Ok(())
    }

    /// Adds an in-memory reader of `bytes` at `vfs`, counting its bytes.
    fn insert_memory(
        &mut self,
        bytes: Vec<u8>,
        mtime_ms: u64,
        vfs: String,
    ) -> Result<u64, FsError> {
        let len = bytes.len() as u64;
        self.memory_room(len)?;
        let id = self.insert(Handle::Reader(Reader {
            content: Content::Memory(Arc::new(bytes), mtime_ms),
            vfs,
        }))?;
        self.shared_bytes += len;
        Ok(id)
    }

    /// Closes every reader and gives their `/shared` bytes back: the runtime that opened them
    /// is gone. Watches are left alone.
    pub(super) fn close_readers(&mut self) {
        self.map.retain(|_, h| !matches!(h, Handle::Reader(_)));
        self.shared_bytes = 0;
    }

    /// The content and VFS path of reader `id`; `invalid` once it is closed.
    fn reader(&self, id: u64) -> Result<(Content, String), FsError> {
        match self.map.get(&id) {
            Some(Handle::Reader(r)) => Ok((r.content.clone(), r.vfs.clone())),
            _ => Err(FsError::invalid(format!("reader {id} is closed"))),
        }
    }
}

pub(super) fn open(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    // Every symlink is refused, so `noFollow` (refuse a final symlink) always holds.
    let a: PathArgs = parse_args(args)?;
    let r = vfs.resolve(&a.path, FsOp::Read, a.call.as_deref())?;
    if r.shared().is_some() {
        // Checked before the provider reads (by the stated size) and again with the real length.
        let (bytes, mtime_ms) = shared::read(vfs, &r, |size| vfs.handles().memory_room(size))?;
        let id = vfs.handles().insert_memory(bytes, mtime_ms, r.vfs)?;
        return Ok(json!({ "id": id }));
    }
    let file = open_nofollow(OpenOptions::new().read(true), r.disk()?, &r.vfs)?;
    let meta = file.metadata().map_err(|e| FsError::io(&r.vfs, &e))?;
    if meta.is_dir() {
        return Err(FsError::new(
            "is_directory",
            format!("{}: is a directory", r.vfs),
        ));
    }
    if !meta.is_file() {
        return Err(FsError::invalid(format!("{}: not a regular file", r.vfs)));
    }
    let id = vfs.handles().insert(Handle::Reader(Reader {
        content: Content::File(Arc::new(file)),
        vfs: r.vfs,
    }))?;
    Ok(json!({ "id": id }))
}

pub(super) fn info(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let IdArgs { id } = parse_args(args)?;
    match vfs.handles().reader(id)? {
        (Content::File(file), path) => {
            let meta = file.metadata().map_err(|e| FsError::io(&path, &e))?;
            file_info(&path, &meta)
        }
        (Content::Memory(bytes, mtime_ms), path) => {
            Ok(shared::reader_info(&path, bytes.len(), mtime_ms))
        }
    }
}

#[derive(Deserialize)]
struct ReadArgs {
    #[serde(deserialize_with = "safe_uint")]
    id: u64,
    #[serde(deserialize_with = "safe_uint")]
    offset: u64,
    #[serde(deserialize_with = "safe_uint")]
    length: u64,
}

pub(super) fn read(vfs: &Vfs, args: &Value, bufs: &mut Bufs) -> Result<Value, FsError> {
    let ReadArgs { id, offset, length } = parse_args(args)?;
    // Not holding the table lock while reading.
    let (file, path) = match vfs.handles().reader(id)? {
        (Content::File(file), path) => (file, path),
        (Content::Memory(bytes, _), _) => {
            let start = usize::try_from(offset)
                .unwrap_or(usize::MAX)
                .min(bytes.len());
            let want = usize::try_from(length.min(MAX_READ_CHUNK)).unwrap_or(usize::MAX);
            let end = start.saturating_add(want).min(bytes.len());
            return bufs
                .attach(bytes[start..end].to_vec())
                .map_err(|e| FsError::invalid(e.to_string()));
        }
    };
    let size = file.metadata().map_err(|e| FsError::io(&path, &e))?.len();
    // A short read is fine: callers read again for the rest.
    let want = length.min(MAX_READ_CHUNK).min(size.saturating_sub(offset));
    let mut buf = vec![0u8; usize::try_from(want).unwrap_or(usize::MAX)];
    let mut filled = 0;
    while filled < buf.len() {
        match file.read_at(&mut buf[filled..], offset + filled as u64) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(FsError::io(&path, &e)),
        }
    }
    buf.truncate(filled);
    bufs.attach(buf)
        .map_err(|e| FsError::invalid(e.to_string()))
}

pub(super) fn close(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    // Closing twice is fine; a watch id is left alone (`vfs_watch_stop` ends a watch).
    let IdArgs { id } = parse_args(args)?;
    let mut handles = vfs.handles();
    if let Some(Handle::Reader(r)) = handles.map.get(&id) {
        if let Content::Memory(bytes, _) = &r.content {
            handles.shared_bytes -= bytes.len() as u64;
        }
        handles.map.remove(&id);
    }
    Ok(json!({}))
}
