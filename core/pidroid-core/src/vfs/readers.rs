//! The VFS handle table: binary readers, writers ([`super::writers`]) and watches ([`super::watch`]), sharing one cap
//! of [`MAX_VFS_HANDLES`]. A reader holds its open [`File`], so it keeps reading the file it opened even after its path
//! is renamed or replaced. A `/shared` reader holds the descriptor its provider gave, or a copy of the content when that
//! cannot seek ([`super::shared::open`]).

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::os::unix::fs::FileExt;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{json, Value};

use super::ops::open_nofollow;
use super::watch::Watch;
use super::writers::Writer;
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
    file: Arc<File>,
    vfs: String,
    /// A `/shared` file's time of change, as its provider states it.
    mtime_ms: Option<u64>,
}

pub(crate) enum Handle {
    Reader(Arc<Reader>),
    Writer(Arc<Writer>),
    Watch(Arc<Watch>),
}

#[derive(Default)]
pub(crate) struct Handles {
    pub(super) map: HashMap<u64, Handle>,
    /// Snapshot entries held by all watches together (at most `MAX_WATCH_ENTRIES`).
    pub(super) watch_entries: usize,
}

/// What `vfs_reader_info` and `vfs_reader_read` serve.
enum Open {
    Reader(Arc<Reader>),
    Writer(Arc<Writer>),
}

/// An id for a new handle: the low 53 bits of `draw`, drawn again while that is zero or a handle's.
/// Ids are random because whoever holds one uses the handle, and every extension shares one
/// JavaScript realm: an id must not be guessed from another.
fn free_id<T>(
    taken: &HashMap<u64, T>,
    mut draw: impl FnMut() -> Result<u64, FsError>,
) -> Result<u64, FsError> {
    loop {
        // `Number.MAX_SAFE_INTEGER`: the id passes through JavaScript.
        let id = draw()? & ((1 << 53) - 1);
        if id != 0 && !taken.contains_key(&id) {
            return Ok(id);
        }
    }
}

impl Handles {
    /// Adds `h` and returns its id; at the cap, `invalid` with `LimitExceeded`.
    pub(crate) fn insert(&mut self, h: Handle) -> Result<u64, FsError> {
        self.handle_room()?;
        let id = free_id(&self.map, || {
            getrandom::u64().map_err(|e| FsError::new("unknown", format!("random: {e}")))
        })?;
        self.map.insert(id, h);
        Ok(id)
    }

    /// `invalid` with `LimitExceeded` at the handle cap.
    pub(super) fn handle_room(&self) -> Result<(), FsError> {
        if self.map.len() >= MAX_VFS_HANDLES {
            return Err(FsError::invalid(format!(
                "LimitExceeded: at most {MAX_VFS_HANDLES} VFS handles may be open"
            )));
        }
        Ok(())
    }

    /// Closes every reader and writer (what a writer staged is discarded): the runtime that
    /// opened them is gone. Watches are left alone.
    pub(super) fn close_files(&mut self) {
        self.map.retain(|_, h| matches!(h, Handle::Watch(_)));
    }

    /// The reader or writer `id`; `invalid` once it is closed.
    fn open(&self, id: u64) -> Result<Open, FsError> {
        match self.map.get(&id) {
            Some(Handle::Reader(r)) => Ok(Open::Reader(r.clone())),
            Some(Handle::Writer(w)) => Ok(Open::Writer(w.clone())),
            _ => Err(FsError::invalid(format!("reader {id} is closed"))),
        }
    }

    /// The writer `id`; `invalid` once it is closed.
    pub(super) fn writer(&self, id: u64) -> Result<Arc<Writer>, FsError> {
        match self.map.get(&id) {
            Some(Handle::Writer(w)) => Ok(w.clone()),
            _ => Err(FsError::invalid(format!("writer {id} is closed"))),
        }
    }

    /// Takes the writer `id` out of the table, if it is there.
    pub(super) fn remove_writer(&mut self, id: u64) -> Option<Arc<Writer>> {
        match self.map.get(&id) {
            Some(Handle::Writer(_)) => match self.map.remove(&id) {
                Some(Handle::Writer(w)) => Some(w),
                _ => None,
            },
            _ => None,
        }
    }
}

pub(super) fn open(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    // Every symlink is refused, so `noFollow` (refuse a final symlink) always holds.
    let a: PathArgs = parse_args(args)?;
    let r = vfs.resolve(&a.path, FsOp::Read, a.call.as_deref())?;
    if r.shared().is_some() {
        // At the handle cap, refused before the provider opens anything.
        vfs.handles().handle_room()?;
        let (file, mtime_ms) = shared::open(vfs, &r)?;
        let id = vfs.handles().insert(Handle::Reader(Arc::new(Reader {
            file: Arc::new(file),
            vfs: r.vfs,
            mtime_ms: Some(mtime_ms),
        })))?;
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
    let id = vfs.handles().insert(Handle::Reader(Arc::new(Reader {
        file: Arc::new(file),
        vfs: r.vfs,
        mtime_ms: None,
    })))?;
    Ok(json!({ "id": id }))
}

pub(super) fn info(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let IdArgs { id } = parse_args(args)?;
    // The table's lock is not held while the file is looked at.
    let open = vfs.handles().open(id)?;
    let (file, path, mtime_ms) = match &open {
        Open::Reader(r) => (&r.file, &r.vfs, r.mtime_ms),
        Open::Writer(w) => (&w.file, &w.vfs, None),
    };
    let meta = file.metadata().map_err(|e| FsError::io(path, &e))?;
    let mut info = file_info(path, &meta)?;
    if let Some(ms) = mtime_ms {
        info["mtimeMs"] = json!(ms);
    }
    Ok(info)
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
    let open = vfs.handles().open(id)?;
    let (file, path) = match &open {
        Open::Reader(r) => (&r.file, &r.vfs),
        Open::Writer(w) => {
            w.check_read(vfs)?;
            (&w.file, &w.vfs)
        }
    };
    let size = file.metadata().map_err(|e| FsError::io(path, &e))?.len();
    // A short read is fine: callers read again for the rest.
    let want = length.min(MAX_READ_CHUNK).min(size.saturating_sub(offset));
    let mut buf = vec![0u8; usize::try_from(want).unwrap_or(usize::MAX)];
    let mut filled = 0;
    while filled < buf.len() {
        match file.read_at(&mut buf[filled..], offset + filled as u64) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(FsError::io(path, &e)),
        }
    }
    buf.truncate(filled);
    bufs.attach(buf)
        .map_err(|e| FsError::invalid(e.to_string()))
}

pub(super) fn close(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    // Closing twice is fine; other handles are left alone (`vfs_writer_close`, `vfs_watch_stop`).
    let IdArgs { id } = parse_args(args)?;
    let mut handles = vfs.handles();
    if let Some(Handle::Reader(_)) = handles.map.get(&id) {
        handles.map.remove(&id);
    }
    Ok(json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_handle_id_is_a_free_nonzero_safe_integer() {
        let taken = HashMap::from([(7, ())]);
        let mut drawn = [0, 7, 1 << 53, (1 << 53) | 7, 9].into_iter();
        // Only the low 53 bits count: 2^53 reads as 0, and 2^53 + 7 as the taken 7.
        assert_eq!(free_id(&taken, || Ok(drawn.next().unwrap())).unwrap(), 9);
    }
}
