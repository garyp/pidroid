//! Files written through a handle, a piece at a time (`vfs_open_writer`, `vfs_writer_write`, `vfs_writer_close`). A
//! writer is in the table of [`super::readers`], whose `vfs_reader_info` and `vfs_reader_read` serve it too.
//!
//! The flags are those of Node's `open` (`r+`, `w`, `wx`, `a`) and `replace`. On a disk mount Node's write in place, as
//! in Node: what was written before a failure stays. `replace` writes to the staging folder, and the file at the path
//! changes when the writer closes with `commit`. In `/shared` every writer is staged.
//!
//! A writer is opened under the permissions of its flag (`r+` needs `read` and `write`, the others `write`), asking as
//! any call does. Each later call checks the verb it uses again and never asks, so a writer ends with a "Once"
//! permission.

use std::fs::{File, OpenOptions};
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{json, Value};

use super::ops::open_nofollow;
use super::readers::Handle;
use super::staging::Staged;
use super::{is_dir, parse_args, shared, FsError, PathArgs, Resolved, Vfs};
use crate::boundary::Bufs;
use crate::broker::capability::{FsOp, Mode};
use crate::broker::Request;
use crate::host_args::{lenient, safe_uint};

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
enum Flag {
    #[serde(rename = "r+")]
    Update,
    #[serde(rename = "w")]
    Write,
    #[serde(rename = "wx")]
    CreateNew,
    #[serde(rename = "a")]
    Append,
    #[serde(rename = "replace")]
    Replace,
}

/// A file open for writing.
pub(crate) struct Writer {
    pub(super) file: Arc<File>,
    /// The path it was opened at.
    pub(super) vfs: String,
    flag: Flag,
    /// The tool call it was opened by, whose leases count for each later call.
    call: Option<String>,
    /// The file's place until the commit, when it is not written in place.
    staged: Option<Staged>,
    /// Whether a commit has anything to put in place.
    changed: AtomicBool,
}

impl Writer {
    /// Whether it may be read now: it was opened for reading, and the permission still holds.
    pub(super) fn check_read(&self, vfs: &Vfs) -> Result<(), FsError> {
        if self.flag != Flag::Update {
            return Err(FsError::invalid(format!(
                "{}: not open for reading",
                self.vfs
            )));
        }
        self.recheck(vfs, FsOp::Read).map(|_| ())
    }

    /// Resolves the path again and checks `op` on it without asking.
    fn recheck(&self, vfs: &Vfs, op: FsOp) -> Result<Resolved, FsError> {
        let r = vfs.resolve_unchecked(&self.vfs)?;
        let req = Request::fs(op.verb(), &r.vfs).map_err(|e| FsError::invalid(e.to_string()))?;
        if vfs.broker.check(&req, self.call.as_deref()) != Mode::Allow {
            return Err(FsError::permission_denied(format!(
                "CapabilityRequired: {req}"
            )));
        }
        Ok(r)
    }
}

fn already_exists(vfs: &str) -> FsError {
    FsError::invalid(format!("{vfs}: already exists"))
}

fn is_directory(vfs: &str) -> FsError {
    FsError::new("is_directory", format!("{vfs}: is a directory"))
}

#[derive(Deserialize)]
struct OpenArgs {
    #[serde(flatten)]
    at: PathArgs,
    flag: Flag,
}

/// `vfs_open_writer {path, flag, call?}` → `{id, staged}`. `staged`: the file at the path changes at the commit.
pub(super) fn open(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let OpenArgs { at, flag } = parse_args(args)?;
    let call = at.call.as_deref();
    let r = vfs.resolve_unchecked(&at.path)?;
    if r.shared().is_some() {
        shared::refuse_unwritable(vfs, &r)?;
    }
    if flag == Flag::Update {
        vfs.authorize(&r, FsOp::Read, call)?;
    }
    vfs.authorize(&r, FsOp::Write, call)?;
    // Before anything changes: `w` empties the file.
    vfs.handles().handle_room()?;
    let (file, staged, changed) = if r.shared().is_some() {
        let (staged, changed) = open_shared(vfs, &r, flag)?;
        (staged.file.clone(), Some(staged), changed)
    } else if flag == Flag::Replace {
        if is_dir(r.disk()?) {
            return Err(is_directory(&r.vfs));
        }
        let staged = vfs.stage(&r.vfs, false)?;
        (staged.file.clone(), Some(staged), true)
    } else {
        (Arc::new(open_in_place(vfs, &r, flag, call)?), None, false)
    };
    let is_staged = staged.is_some();
    let id = vfs.handles().insert(Handle::Writer(Arc::new(Writer {
        file,
        vfs: r.vfs,
        flag,
        call: at.call,
        staged,
        changed: AtomicBool::new(changed),
    })))?;
    Ok(json!({ "id": id, "staged": is_staged }))
}

fn open_in_place(
    vfs: &Vfs,
    r: &Resolved,
    flag: Flag,
    call: Option<&str>,
) -> Result<File, FsError> {
    let disk = r.disk()?;
    let mut opts = OpenOptions::new();
    match flag {
        Flag::Append => opts.append(true),
        Flag::Update => opts.read(true).write(true),
        _ => opts.write(true),
    };
    if flag != Flag::Update {
        // Only a file this call itself creates is its own.
        match open_nofollow(opts.clone().create_new(true), disk, &r.vfs) {
            Ok(file) => {
                vfs.note_made(call, &r.vfs);
                return Ok(file);
            }
            Err(_) if flag != Flag::CreateNew => {}
            Err(_) if std::fs::symlink_metadata(disk).is_ok() => {
                return Err(already_exists(&r.vfs));
            }
            Err(e) => return Err(e),
        }
    }
    vfs.disown(call, &r.vfs);
    opts.truncate(flag == Flag::Write)
        .create(flag != Flag::Update);
    let file = open_nofollow(&mut opts, disk, &r.vfs)?;
    let meta = file.metadata().map_err(|e| FsError::io(&r.vfs, &e))?;
    if !meta.is_file() {
        return Err(FsError::invalid(format!("{}: not a regular file", r.vfs)));
    }
    Ok(file)
}

/// The staged file of a `/shared` document, with the document's content when `flag` keeps it, and whether closing it
/// publishes it even when nothing is written.
fn open_shared(vfs: &Vfs, r: &Resolved, flag: Flag) -> Result<(Staged, bool), FsError> {
    let exists = match shared::is_file(vfs, r) {
        Ok(true) => true,
        Ok(false) => return Err(is_directory(&r.vfs)),
        Err(e) if e.code == "not_found" && flag != Flag::Update => false,
        Err(e) => return Err(e),
    };
    if exists && flag == Flag::CreateNew {
        return Err(already_exists(&r.vfs));
    }
    let staged = vfs.stage(&r.vfs, flag == Flag::Append)?;
    let keeps = exists && matches!(flag, Flag::Update | Flag::Append);
    if keeps {
        let (from, _) = shared::open(vfs, r)?;
        vfs.copy_in(&r.vfs, &from, &staged.file)?;
    }
    Ok((staged, !keeps))
}

#[derive(Deserialize)]
struct WriteArgs {
    #[serde(deserialize_with = "safe_uint")]
    id: u64,
    #[serde(deserialize_with = "safe_uint")]
    offset: u64,
}

/// `vfs_writer_write {id, offset, data}`: all of the buffer at `offset`; a writer opened with `a` appends it.
pub(super) fn write(vfs: &Vfs, args: &Value, bufs: &mut Bufs) -> Result<Value, FsError> {
    let data = args
        .get("data")
        .and_then(|v| bufs.get(v))
        .ok_or_else(|| FsError::invalid("data must be an attached buffer"))?;
    let WriteArgs { id, offset } = parse_args(args)?;
    let w = vfs.handles().writer(id)?;
    w.recheck(vfs, FsOp::Write)?;
    let _room = vfs.claim(&w.vfs, data.len() as u64)?;
    if !data.is_empty() {
        w.changed.store(true, Ordering::SeqCst);
    }
    // On Linux a file opened for appending takes every write at its end.
    w.file
        .write_all_at(data, offset)
        .map_err(|e| FsError::io(&w.vfs, &e))?;
    Ok(json!({}))
}

#[derive(Deserialize)]
struct CloseArgs {
    #[serde(deserialize_with = "safe_uint")]
    id: u64,
    #[serde(default, deserialize_with = "lenient")]
    commit: bool,
}

/// `vfs_writer_close {id, commit}`. Without `commit` what was staged is discarded, and closing twice is fine.
pub(super) fn close(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let CloseArgs { id, commit } = parse_args(args)?;
    let writer = vfs.handles().remove_writer(id);
    if commit {
        let w = writer.ok_or_else(|| FsError::invalid(format!("writer {id} is closed")))?;
        // A write still running holds the writer too; its staged file cannot be put in place under it.
        let w = Arc::into_inner(w)
            .ok_or_else(|| FsError::invalid(format!("writer {id} is still being written")))?;
        w.commit(vfs)?;
    }
    Ok(json!({}))
}

impl Writer {
    fn commit(mut self, vfs: &Vfs) -> Result<(), FsError> {
        let Some(staged) = self.staged.take() else {
            return Ok(());
        };
        if !self.changed.load(Ordering::SeqCst) {
            return Ok(());
        }
        // Minutes can have passed since it was opened.
        let r = self.recheck(vfs, FsOp::Write)?;
        if r.shared().is_some() {
            if self.flag == Flag::CreateNew && shared::is_file(vfs, &r).is_ok() {
                return Err(already_exists(&r.vfs));
            }
            return shared::publish(vfs, &r, staged);
        }
        let (disk, call) = (r.disk()?, self.call.as_deref());
        if is_dir(disk) {
            return Err(is_directory(&r.vfs));
        }
        let io = |e: std::io::Error| FsError::io(&r.vfs, &e);
        vfs.make_parents(disk, &r.vfs, call).map_err(io)?;
        let new = std::fs::symlink_metadata(disk).is_err();
        staged.place(disk).map_err(io)?;
        if new {
            vfs.note_made(call, &r.vfs);
        } else {
            vfs.disown(call, &r.vfs);
        }
        Ok(())
    }
}
