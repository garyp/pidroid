//! The path-based VFS operations. Each runs on the blocking pool (see [`Vfs::host_fns`]).
//!
//! Files are opened with `O_NOFOLLOW` as well, so a symlink planted on the final component
//! after [`validated_path`](super::validated_path) checked it still fails.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use rustix::fs::{flock, FlockOperation};
use serde::Deserialize;
use serde_json::{json, Value};

use super::path::{normalize_lexical, DISK_MOUNTS};
use super::{file_info, is_dir, parse_args, shared, FsError, PathArgs, Resolved, Vfs};
use crate::boundary::Bufs;
use crate::broker::capability::{FsOp, Mount};
use crate::broker::JOB_ROOT;
use crate::host_args::{lenient, safe_uint};
use crate::rename::rename_no_replace;

/// Where `vfs_temp` creates its files and directories.
const TEMP_DIR: &str = "/workspace/.tmp";

/// Opens `p` with `opts` and `O_NOFOLLOW`; a symlink there is `permission_denied`.
pub(super) fn open_nofollow(opts: &mut OpenOptions, p: &Path, vfs: &str) -> Result<File, FsError> {
    open_nofollow_with(opts, 0, p, vfs)
}

/// [`open_nofollow`] plus `extra` open(2) flags (`custom_flags` replaces, so they are combined here).
/// With `O_DIRECTORY` in `extra`, Linux fails a symlink on the final component with `ENOTDIR`, not
/// `ELOOP`, so it comes back `not_directory` rather than `permission_denied`.
fn open_nofollow_with(
    opts: &mut OpenOptions,
    extra: i32,
    p: &Path,
    vfs: &str,
) -> Result<File, FsError> {
    opts.custom_flags(libc::O_NOFOLLOW | extra)
        .open(p)
        .map_err(|e| {
            if e.raw_os_error() == Some(libc::ELOOP) {
                FsError::permission_denied(format!("{vfs}: symbolic links are refused"))
            } else {
                FsError::io(vfs, &e)
            }
        })
}

fn lstat(r: &Resolved) -> Result<std::fs::Metadata, FsError> {
    std::fs::symlink_metadata(r.disk()?).map_err(|e| FsError::io(&r.vfs, &e))
}

/// `true` if the lexical form of `path` is the VFS root.
pub(super) fn is_root(path: &str) -> Result<bool, FsError> {
    Ok(normalize_lexical(path)? == "/")
}

pub(super) fn info(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let a: PathArgs = parse_args(args)?;
    if is_root(&a.path)? {
        return Ok(json!({"name": "", "path": "/", "kind": "directory", "size": 0, "mtimeMs": 0}));
    }
    let r = vfs.resolve(&a.path, FsOp::Read, a.call.as_deref())?;
    if r.shared().is_some() {
        return shared::info(vfs, &r);
    }
    file_info(&r.vfs, &lstat(&r)?)
}

pub(super) fn list(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let a: PathArgs = parse_args(args)?;
    if is_root(&a.path)? {
        let shared = vfs.shared.is_some().then_some(Mount::Shared);
        let mounts: Vec<Value> = DISK_MOUNTS
            .iter()
            .chain(shared.iter())
            .map(|m| {
                json!({"name": &m.as_str()[1..], "path": m.as_str(), "kind": "directory",
                       "size": 0, "mtimeMs": 0})
            })
            .collect();
        return Ok(Value::Array(mounts));
    }
    let r = vfs.resolve(&a.path, FsOp::Read, a.call.as_deref())?;
    if r.shared().is_some() {
        return shared::list(vfs, &r);
    }
    let dir = std::fs::read_dir(r.disk()?).map_err(|e| FsError::io(&r.vfs, &e))?;
    let mut out = Vec::new();
    for entry in dir {
        let entry = entry.map_err(|e| FsError::io(&r.vfs, &e))?;
        // A name that is not UTF-8 cannot be named through the VFS.
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let path = format!("{}/{name}", r.vfs);
        // The job root is closed to callers, so a walk built on listings does not meet it.
        if path == JOB_ROOT {
            continue;
        }
        match std::fs::symlink_metadata(entry.path()) {
            // Removed since it was listed, or of an unsupported kind: not part of the listing.
            Ok(meta) => out.extend(file_info(&path, &meta).ok().map(|v| (name, v))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(FsError::io(&path, &e)),
        }
    }
    listing(&r.vfs, out)
}

/// The most files and folders one listing gives. The runtime reads it whole: 200,000 pass and
/// 300,000 exhaust its 256 MiB heap, which would restart it.
const MAX_LISTED: usize = 200_000;

/// The answer for the folder `at`: its entries, given with their names, in the order of these.
pub(super) fn listing(at: &str, mut entries: Vec<(String, Value)>) -> Result<Value, FsError> {
    if entries.len() > MAX_LISTED {
        return Err(FsError::invalid(format!(
            "The folder {at} has more than 200,000 files, more than PiDroid can list at once"
        )));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(Value::Array(entries.into_iter().map(|(_, v)| v).collect()))
}

#[derive(Deserialize)]
struct WriteArgs {
    #[serde(flatten)]
    at: PathArgs,
    #[serde(default, deserialize_with = "lenient")]
    append: bool,
}

/// Up to `MAX_CALL_BYTES` (what one host call carries), written under one authorization. The buffer is read, not taken: a write that asks runs
/// again once answered ([`Vfs::host_fns`]). A write that fails leaves the file as it was ([`write_file`]).
pub(super) fn write(vfs: &Vfs, args: &Value, bufs: &mut Bufs) -> Result<Value, FsError> {
    let data = args
        .get("data")
        .and_then(|v| bufs.get(v))
        .ok_or_else(|| FsError::invalid("data must be an attached buffer"))?;
    let WriteArgs { at, append } = parse_args(args)?;
    let call = at.call.as_deref();
    let r = vfs.resolve_unchecked(&at.path)?;
    if r.shared().is_some() {
        return shared::write(vfs, &r, data, append, call);
    }
    vfs.authorize(&r, FsOp::Write, call)?;
    let disk = r.disk()?;
    let _room = vfs.claim(&r.vfs, data.len() as u64)?;
    vfs.make_parents(disk, &r.vfs, call)
        .map_err(|e| FsError::io(&r.vfs, &e))?;
    write_file(vfs, &r, data, append, call)?;
    Ok(json!({}))
}

/// Writes `data` as the content of the file of `r`, or after its end with `append`. New content is written to the
/// staging folder and then takes the file's place, so a failure (a full disk) leaves the old file, or none. A reader or
/// writer already open on the replaced file stays on the old one.
fn write_file(
    vfs: &Vfs,
    r: &Resolved,
    data: &[u8],
    append: bool,
    call: Option<&str>,
) -> Result<(), FsError> {
    let disk = r.disk()?;
    let io = |e: std::io::Error| FsError::io(&r.vfs, &e);
    let staged = || {
        let staged = vfs.stage(&r.vfs, false)?;
        (&*staged.file).write_all(data).map_err(io)?;
        Ok::<_, FsError>(staged)
    };
    loop {
        // Replacing a file does not open it, so this is what refuses a folder, a symlink, or a file that may not be
        // written.
        let mut opts = OpenOptions::new();
        match open_nofollow(opts.write(true).append(append), disk, &r.vfs) {
            Ok(file) => {
                vfs.disown(call, &r.vfs);
                if append {
                    return append_to(&file, &r.vfs, data);
                }
                return staged()?.replace(disk).map_err(io);
            }
            Err(e) if e.code == "not_found" => {}
            Err(e) => return Err(e),
        }
        match staged()?.place_new(disk) {
            Ok(()) => {
                // Only a file this write itself creates is the call's own.
                vfs.note_made(call, &r.vfs);
                return Ok(());
            }
            // Made meanwhile: it is written as a file that is there.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(io(e)),
        }
    }
}

/// Appends `data` to `file`, open for appending at `what`. When that fails part way, what it added is cut off again.
fn append_to(mut file: &File, what: &str, data: &[u8]) -> Result<(), FsError> {
    use std::io::ErrorKind;
    let io = |e: std::io::Error| FsError::io(what, &e);
    // Held by each append made here until its file is closed, so that cutting back takes off no other one's bytes.
    flock(file, FlockOperation::LockExclusive).map_err(|e| io(e.into()))?;
    let before = file.metadata().map_err(io)?.len();
    let mut added = 0;
    let failed = loop {
        if added == data.len() {
            return Ok(());
        }
        match file.write(&data[added..]) {
            Ok(0) => break ErrorKind::WriteZero.into(),
            Ok(n) => added += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => break e,
        }
    };
    let failed = io(failed);
    // A writer handle takes no lock: where one has added since, the file is left as it is.
    let ours = |m: std::fs::Metadata| m.len() == before + added as u64;
    if added == 0 || (file.metadata().is_ok_and(ours) && file.set_len(before).is_ok()) {
        return Err(failed);
    }
    // The cause stays last: full storage is recognised by the message's ending.
    Err(FsError::new(
        failed.code,
        format!(
            "{what}: it may hold part of what was being added. {}",
            failed.message
        ),
    ))
}

#[derive(Deserialize)]
struct TruncateArgs {
    #[serde(flatten)]
    at: PathArgs,
    #[serde(deserialize_with = "safe_uint")]
    size: u64,
}

pub(super) fn truncate(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let TruncateArgs { at, size } = parse_args(args)?;
    let r = vfs.resolve(&at.path, FsOp::Write, at.call.as_deref())?;
    let file = open_nofollow(OpenOptions::new().write(true), r.disk()?, &r.vfs)?;
    vfs.disown(at.call.as_deref(), &r.vfs);
    file.set_len(size).map_err(|e| FsError::io(&r.vfs, &e))?;
    Ok(json!({}))
}

pub(super) fn flush(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let a: PathArgs = parse_args(args)?;
    let r = vfs.resolve(&a.path, FsOp::Write, a.call.as_deref())?;
    // Opening a directory for writing fails with EISDIR.
    let file = open_nofollow(OpenOptions::new().read(true).write(true), r.disk()?, &r.vfs)?;
    file.sync_all().map_err(|e| FsError::io(&r.vfs, &e))?;
    Ok(json!({}))
}

/// `vfs_flush_dir`: fsync a directory so entries created, renamed or removed in it are durable.
/// [`Vfs::resolve`] refuses a symlink anywhere on the path (`permission_denied`). The directory is
/// then opened with `O_NOFOLLOW | O_DIRECTORY`: a file is `not_directory`, and `O_NOFOLLOW` only
/// guards a symlink planted after `resolve` checked the path, which also fails `not_directory`
/// (`ENOTDIR`).
pub(super) fn flush_dir(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let a: PathArgs = parse_args(args)?;
    let r = vfs.resolve(&a.path, FsOp::Write, a.call.as_deref())?;
    let dir = open_nofollow_with(
        OpenOptions::new().read(true),
        libc::O_DIRECTORY,
        r.disk()?,
        &r.vfs,
    )?;
    dir.sync_all().map_err(|e| FsError::io(&r.vfs, &e))?;
    Ok(json!({}))
}

fn refuse_mount_root(r: &Resolved) -> Result<(), FsError> {
    if r.is_mount_root() {
        Err(FsError::permission_denied(format!(
            "{}: a mount root cannot be removed or renamed",
            r.vfs
        )))
    } else {
        Ok(())
    }
}

/// Authorizes taking `from` away from where it is: a folder goes with what it holds.
fn authorize_taken(
    vfs: &Vfs,
    from: &Resolved,
    disk: &Path,
    call: Option<&str>,
) -> Result<(), FsError> {
    vfs.authorize_taking(from, is_dir(disk), call)
}

#[derive(Deserialize)]
struct RenameArgs {
    from: String,
    to: String,
    #[serde(default, deserialize_with = "lenient")]
    call: Option<String>,
}

pub(super) fn rename(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let a: RenameArgs = parse_args(args)?;
    let call = a.call.as_deref();
    // Mount roots are refused before anything is authorized, and `to` before `from`.
    let from = vfs.resolve_unchecked(&a.from)?;
    let to = vfs.resolve_unchecked(&a.to)?;
    let (from_disk, to_disk) = (from.disk()?, to.disk()?);
    refuse_mount_root(&from)?;
    refuse_mount_root(&to)?;
    vfs.authorize(&to, FsOp::Write, call)?;
    authorize_taken(vfs, &from, from_disk, call)?;
    std::fs::rename(from_disk, to_disk).map_err(|e| FsError::io(&from.vfs, &e))?;
    vfs.unmake(&from.vfs);
    vfs.unmake(&to.vfs);
    Ok(json!({}))
}

/// `vfs_move`: [`rename`] for the agent's `move` tool. It never replaces what is at `to`, stays
/// inside one mount, and creates the missing parent folders of `to`, removing them again if the
/// move fails. `/shared` has no rename.
pub(super) fn move_entry(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let a: RenameArgs = parse_args(args)?;
    let call = a.call.as_deref();
    // What no grant could permit is refused before anything is authorized, so it files no card.
    let from = vfs.resolve_unchecked(&a.from)?;
    let to = vfs.resolve_unchecked(&a.to)?;
    let (from_disk, to_disk) = (from.disk()?, to.disk()?);
    refuse_mount_root(&from)?;
    refuse_mount_root(&to)?;
    if from.mount != to.mount {
        return Err(FsError::permission_denied(format!(
            "{}: cannot be moved to another top-level folder ({})",
            from.vfs,
            to.mount.as_str()
        )));
    }
    if to
        .vfs
        .strip_prefix(&from.vfs)
        .is_some_and(|rest| rest.starts_with('/'))
    {
        return Err(FsError::invalid(format!(
            "{}: a folder cannot be moved into itself",
            from.vfs
        )));
    }
    if from.vfs == to.vfs {
        return Err(FsError::invalid(format!("{}: already exists", to.vfs)));
    }
    vfs.authorize(&to, FsOp::Write, call)?;
    authorize_taken(vfs, &from, from_disk, call)?;
    lstat(&from)?;
    // The missing folders above `to`, deepest first.
    let missing: Vec<&Path> = to_disk
        .ancestors()
        .skip(1)
        .take_while(|p| std::fs::symlink_metadata(p).is_err())
        .collect();
    if let Some(above) = to_disk.ancestors().nth(missing.len() + 1) {
        if !is_dir(above) {
            return Err(FsError::new(
                "not_directory",
                format!("{}: a folder on the way is a file", to.vfs),
            ));
        }
    }
    let moved = match to_disk.parent() {
        Some(parent) => std::fs::create_dir_all(parent),
        None => Ok(()),
    }
    .and_then(|()| rename_no_replace(from_disk, to_disk));
    moved.map_err(|e| {
        for dir in &missing {
            // Only an empty folder goes: whatever else put something there keeps it.
            let _ = std::fs::remove_dir(dir);
        }
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            FsError::invalid(format!("{}: already exists", to.vfs))
        } else {
            FsError::io(&from.vfs, &e)
        }
    })?;
    vfs.unmake(&from.vfs);
    vfs.unmake(&to.vfs);
    Ok(json!({}))
}

/// `{path, call?, recursive?, force?}` (`force` only for `remove`).
#[derive(Deserialize)]
struct TreeArgs {
    #[serde(flatten)]
    at: PathArgs,
    #[serde(default, deserialize_with = "lenient")]
    recursive: bool,
    #[serde(default, deserialize_with = "lenient")]
    force: bool,
}

pub(super) fn mkdir(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let TreeArgs { at, recursive, .. } = parse_args(args)?;
    let call = at.call.as_deref();
    let r = vfs.resolve_unchecked(&at.path)?;
    if r.shared().is_some() {
        return shared::mkdir(vfs, &r, recursive, call);
    }
    let disk = r.disk()?;
    if recursive && is_dir(disk) {
        vfs.authorize(&r, FsOp::Read, call)?;
        return Ok(json!({}));
    }
    vfs.authorize(&r, FsOp::Write, call)?;
    let res = if recursive {
        vfs.make_folders(disk, &r.vfs, call)
            .and_then(|()| std::fs::create_dir_all(disk))
    } else {
        std::fs::create_dir(disk).map(|()| vfs.note_made(call, &r.vfs))
    };
    res.map_err(|e| FsError::io(&r.vfs, &e))?;
    Ok(json!({}))
}

pub(super) fn remove(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let TreeArgs {
        at,
        recursive,
        force,
    } = parse_args(args)?;
    let call = at.call.as_deref();
    let r = vfs.resolve_unchecked(&at.path)?;
    if r.shared().is_some() {
        return shared::remove(vfs, &r, recursive, force, call);
    }
    let disk = r.disk()?;
    refuse_mount_root(&r)?;
    vfs.authorize_taking(&r, recursive && is_dir(disk), call)?;
    let meta = match lstat(&r) {
        Ok(meta) => meta,
        Err(e) if force && e.code == "not_found" => {
            vfs.unmake(&r.vfs);
            return Ok(json!({}));
        }
        Err(e) => return Err(e),
    };
    let res = if !meta.is_dir() {
        std::fs::remove_file(disk)
    } else if recursive {
        // Does not follow symlinks inside the tree.
        std::fs::remove_dir_all(disk)
    } else {
        return Err(FsError::new(
            "is_directory",
            format!("{}: is a directory (remove it with recursive)", r.vfs),
        ));
    };
    // Also after a failure, which may have removed part of it.
    vfs.unmake(&r.vfs);
    match res {
        Err(e) if force && e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        res => res.map(|_| json!({})).map_err(|e| FsError::io(&r.vfs, &e)),
    }
}

pub(super) fn canonical(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let a: PathArgs = parse_args(args)?;
    if is_root(&a.path)? {
        return Ok(json!("/"));
    }
    // Symlinks are refused, so the normalized path of an existing entry is canonical.
    let r = vfs.resolve(&a.path, FsOp::Read, a.call.as_deref())?;
    if r.shared().is_some() {
        return shared::canonical(vfs, &r);
    }
    lstat(&r)?;
    Ok(json!(r.vfs))
}

#[derive(Deserialize)]
struct ExistsArgs {
    path: String,
    /// As [`PathArgs::call`].
    #[serde(default, deserialize_with = "lenient")]
    call: Option<String>,
    /// Answer only where `read` is allowed with no tool call's leases, and file no card or
    /// notice elsewhere: a tool call's declaration looks up its path before its gate.
    #[serde(default)]
    quiet: bool,
    /// Answer `true` only for a folder.
    #[serde(default)]
    directory: bool,
}

pub(super) fn exists(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let a: ExistsArgs = parse_args(args)?;
    if is_root(&a.path)? {
        return Ok(json!(true));
    }
    let resolved = if a.quiet {
        vfs.resolve_if_allowed(&a.path, FsOp::Read)
    } else {
        vfs.resolve(&a.path, FsOp::Read, a.call.as_deref())
    };
    let r = match resolved {
        // `/shared` without a provider.
        Err(e) if e.code == "not_found" => return Ok(json!(false)),
        r => r?,
    };
    if r.shared().is_some() {
        if a.directory {
            return Ok(json!(shared::info(vfs, &r)?["kind"] == "directory"));
        }
        return shared::exists(vfs, &r);
    }
    match lstat(&r) {
        Ok(meta) => Ok(json!(!a.directory || meta.is_dir())),
        Err(e) if e.code == "not_found" => Ok(json!(false)),
        Err(e) => Err(e),
    }
}

#[derive(Deserialize)]
struct TempArgs {
    kind: String,
    #[serde(default, deserialize_with = "lenient")]
    prefix: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    suffix: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    call: Option<String>,
}

/// The optional string argument `name` (`value`) used as part of a file name: no `/` or NUL.
fn name_part<'a>(name: &str, value: Option<&'a str>, default: &'a str) -> Result<&'a str, FsError> {
    let s = value.unwrap_or(default);
    if s.contains(['/', '\0']) || s.len() > 200 {
        return Err(FsError::invalid(format!(
            "{name} must be at most 200 bytes without '/' or NUL"
        )));
    }
    Ok(s)
}

pub(super) fn temp(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let a: TempArgs = parse_args(args)?;
    let dir = match a.kind.as_str() {
        "dir" => true,
        "file" => false,
        k => return Err(FsError::invalid(format!("unknown temp kind {k:?}"))),
    };
    let prefix = name_part("prefix", a.prefix.as_deref(), "tmp-")?;
    let suffix = if dir {
        ""
    } else {
        name_part("suffix", a.suffix.as_deref(), "")?
    };
    let mut rand = [0u8; 8];
    getrandom::fill(&mut rand).map_err(|e| FsError::new("unknown", format!("random: {e}")))?;
    let rand: String = rand.iter().map(|b| format!("{b:02x}")).collect();
    let r = vfs.resolve(
        &format!("{TEMP_DIR}/{prefix}{rand}{suffix}"),
        FsOp::Write,
        a.call.as_deref(),
    )?;
    let disk = r.disk()?;
    if let Some(parent) = disk.parent() {
        std::fs::create_dir_all(parent).map_err(|e| FsError::io(TEMP_DIR, &e))?;
    }
    if dir {
        std::fs::create_dir(disk).map_err(|e| FsError::io(&r.vfs, &e))?;
    } else {
        open_nofollow(
            OpenOptions::new().write(true).create_new(true),
            disk,
            &r.vfs,
        )?;
    }
    Ok(json!(r.vfs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listing_is_in_order_and_not_too_long() {
        let entries = |n: usize| -> Vec<_> {
            (0..n)
                .rev()
                .map(|i| (format!("{i:06}"), json!(i)))
                .collect()
        };
        assert_eq!(listing("/files/a", entries(3)).unwrap(), json!([0, 1, 2]));
        assert!(listing("/files/a", entries(MAX_LISTED)).is_ok());
        let e = listing("/files/a", entries(MAX_LISTED + 1)).unwrap_err();
        assert_eq!(
            e.message,
            "The folder /files/a has more than 200,000 files, more than PiDroid can list at once"
        );
    }
}
