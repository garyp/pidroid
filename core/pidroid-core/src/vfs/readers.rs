//! The VFS handle table: binary readers and watches ([`super::watch`]), sharing one cap of
//! [`MAX_VFS_HANDLES`]. A reader holds its open [`File`], so it keeps reading the file it opened
//! even after its path is renamed or replaced. A `/shared` reader holds the whole file, read at
//! open (at most [`MAX_SHARED_READ`](super::shared::MAX_SHARED_READ) bytes).

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicU64, Ordering};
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
    /// A `/shared` reader's bytes, counted until the reader is dropped.
    _memory: Option<MemoryReservation>,
}

/// Bytes counted against [`MAX_SHARED_READER_BYTES`] from [`Handles::reserve_memory`] until it
/// is dropped: reserved by a `/shared` open before its provider reads, then held by the reader
/// ([`Handles::insert_memory`]) until it closes. An open that fails gives the bytes back by
/// dropping it.
pub(crate) struct MemoryReservation {
    bytes: u64,
    held: Arc<AtomicU64>,
}

impl Drop for MemoryReservation {
    fn drop(&mut self) {
        self.held.fetch_sub(self.bytes, Ordering::SeqCst);
    }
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
    /// Bytes reserved by `/shared` opens in flight and held by in-memory readers together (at
    /// most [`MAX_SHARED_READER_BYTES`]); each [`MemoryReservation`] gives its bytes back when
    /// dropped. Only grown under the table's lock, so reservations never overshoot.
    shared_bytes: Arc<AtomicU64>,
}

/// The most bytes all `/shared` readers together may hold.
pub const MAX_SHARED_READER_BYTES: u64 = 64 << 20;

/// How a refusal of the `/shared` reader budget starts.
const NO_ROOM: &str = "LimitExceeded: open /shared readers may hold at most";

/// Whether `e` is [`Handles::reserve_memory`]'s refusal.
pub(super) fn is_no_room(e: &FsError) -> bool {
    e.message.starts_with(NO_ROOM)
}

impl Handles {
    /// Adds `h` and returns its id; at the cap, `invalid` with `LimitExceeded`.
    pub(crate) fn insert(&mut self, h: Handle) -> Result<u64, FsError> {
        self.handle_room()?;
        self.next += 1;
        self.map.insert(self.next, h);
        Ok(self.next)
    }

    /// `invalid` with `LimitExceeded` at the handle cap.
    fn handle_room(&self) -> Result<(), FsError> {
        if self.map.len() >= MAX_VFS_HANDLES {
            return Err(FsError::invalid(format!(
                "LimitExceeded: at most {MAX_VFS_HANDLES} VFS handles may be open"
            )));
        }
        Ok(())
    }

    /// Reserves `bytes` of the `/shared` reader budget for a read about to start (a reader's
    /// open, or a grep): `invalid` with `LimitExceeded` past [`MAX_SHARED_READER_BYTES`].
    pub(crate) fn reserve_memory(&mut self, bytes: u64) -> Result<MemoryReservation, FsError> {
        self.grow(bytes)?;
        Ok(MemoryReservation {
            bytes,
            held: self.shared_bytes.clone(),
        })
    }

    /// Counts `bytes` more, unless that passes [`MAX_SHARED_READER_BYTES`].
    fn grow(&self, bytes: u64) -> Result<(), FsError> {
        let held = self.shared_bytes.load(Ordering::SeqCst);
        if held.saturating_add(bytes) > MAX_SHARED_READER_BYTES {
            return Err(FsError::invalid(format!(
                "{NO_ROOM} {MAX_SHARED_READER_BYTES} bytes together"
            )));
        }
        self.shared_bytes.fetch_add(bytes, Ordering::SeqCst);
        Ok(())
    }

    /// Adds an in-memory reader of `bytes` at `vfs`, which then holds `memory` (resized to the
    /// real length; growing it must fit the budget). On an error `memory` is dropped, giving
    /// its bytes back.
    fn insert_memory(
        &mut self,
        mut memory: MemoryReservation,
        bytes: Vec<u8>,
        mtime_ms: u64,
        vfs: String,
    ) -> Result<u64, FsError> {
        let len = bytes.len() as u64;
        if len > memory.bytes {
            self.grow(len - memory.bytes)?;
        } else {
            self.shared_bytes
                .fetch_sub(memory.bytes - len, Ordering::SeqCst);
        }
        memory.bytes = len;
        self.insert(Handle::Reader(Reader {
            content: Content::Memory(Arc::new(bytes), mtime_ms),
            vfs,
            _memory: Some(memory),
        }))
    }

    /// Closes every reader, giving their `/shared` bytes back: the runtime that opened them
    /// is gone. Watches are left alone.
    pub(super) fn close_readers(&mut self) {
        self.map.retain(|_, h| !matches!(h, Handle::Reader(_)));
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
        // Reserved before the provider reads (the stated size, or the whole cap when it states
        // none), so concurrent opens cannot all pass the check; resized to the real length
        // when the reader is added.
        // At the handle cap, refused before the provider reads.
        vfs.handles().handle_room()?;
        let (bytes, mtime_ms, memory) = shared::read(vfs, &r, shared::MAX_SHARED_READ, true)?;
        let memory = memory.expect("reserved");
        let id = vfs
            .handles()
            .insert_memory(memory, bytes, mtime_ms, r.vfs)?;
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
        _memory: None,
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
    if let Some(Handle::Reader(_)) = handles.map.get(&id) {
        // Dropping the reader gives its `/shared` bytes back.
        handles.map.remove(&id);
    }
    Ok(json!({}))
}
