//! The VFS handle table: binary readers and watches ([`super::watch`]), sharing one cap of
//! [`MAX_VFS_HANDLES`]. A reader holds its open [`File`], so it keeps reading the file it opened
//! even after its path is renamed or replaced.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::os::unix::fs::FileExt;
use std::sync::Arc;

use serde_json::{json, Value};

use super::ops::open_nofollow;
use super::watch::Watch;
use super::{bool_arg, call_arg, file_info, str_arg, uint_arg, FsError, Vfs, MAX_VFS_HANDLES};
use crate::boundary::Bufs;
use crate::broker::capability::FsOp;
use crate::runtime::MAX_CALL_BYTES;

/// Most bytes one `vfs_reader_read` returns (a longer request is clamped: a short read). Files
/// are read whole only through readers.
const MAX_READ_CHUNK: u64 = MAX_CALL_BYTES as u64;

/// An open regular file and the VFS path it was opened at.
pub(crate) struct Reader {
    file: Arc<File>,
    vfs: String,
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
}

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

    /// The open file and VFS path of reader `id`; `invalid` once it is closed.
    fn reader(&self, id: u64) -> Result<(Arc<File>, String), FsError> {
        match self.map.get(&id) {
            Some(Handle::Reader(r)) => Ok((r.file.clone(), r.vfs.clone())),
            _ => Err(FsError::invalid(format!("reader {id} is closed"))),
        }
    }
}

pub(super) fn open(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    // Every symlink is refused, so `noFollow` (refuse a final symlink) always holds.
    let _no_follow = bool_arg(args, "noFollow");
    let r = vfs.resolve(str_arg(args, "path")?, FsOp::Read, call_arg(args))?;
    let file = open_nofollow(OpenOptions::new().read(true), &r.disk, &r.vfs)?;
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
        file: Arc::new(file),
        vfs: r.vfs,
    }))?;
    Ok(json!({ "id": id }))
}

pub(super) fn info(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let (file, path) = vfs.handles().reader(uint_arg(args, "id")?)?;
    let meta = file.metadata().map_err(|e| FsError::io(&path, &e))?;
    file_info(&path, &meta)
}

pub(super) fn read(vfs: &Vfs, args: &Value, bufs: &mut Bufs) -> Result<Value, FsError> {
    let id = uint_arg(args, "id")?;
    let (offset, length) = (uint_arg(args, "offset")?, uint_arg(args, "length")?);
    // Not holding the table lock while reading.
    let (file, path) = vfs.handles().reader(id)?;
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
    let id = uint_arg(args, "id")?;
    let mut handles = vfs.handles();
    if matches!(handles.map.get(&id), Some(Handle::Reader(_))) {
        handles.map.remove(&id);
    }
    Ok(json!({}))
}
