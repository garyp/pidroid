//! The path-based VFS operations. Each runs on the blocking pool (see [`Vfs::host_fns`]).
//!
//! Files are opened with `O_NOFOLLOW` as well, so a symlink planted on the final component
//! after [`validated_path`](super::validated_path) checked it still fails.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use serde_json::{json, Value};

use super::path::{normalize_lexical, DISK_MOUNTS};
use super::{
    bool_arg, call_arg, file_info, is_dir, shared, str_arg, uint_arg, FsError, Resolved, Vfs,
};
use crate::boundary::Bufs;
use crate::broker::capability::{FsOp, Mount};

/// Where `vfs_temp` creates its files and directories.
const TEMP_DIR: &str = "/workspace/.tmp";

/// Opens `p` with `opts` and `O_NOFOLLOW`; a symlink there is `permission_denied`.
pub(super) fn open_nofollow(opts: &mut OpenOptions, p: &Path, vfs: &str) -> Result<File, FsError> {
    opts.custom_flags(libc::O_NOFOLLOW).open(p).map_err(|e| {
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

/// `true` if the lexical form of the `path` argument is the VFS root.
pub(super) fn is_root(args: &Value) -> Result<bool, FsError> {
    Ok(normalize_lexical(str_arg(args, "path")?)? == "/")
}

pub(super) fn info(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    if is_root(args)? {
        return Ok(json!({"name": "", "path": "/", "kind": "directory", "size": 0, "mtimeMs": 0}));
    }
    let r = vfs.resolve(str_arg(args, "path")?, FsOp::Read, call_arg(args))?;
    if r.shared().is_some() {
        return shared::info(vfs, &r);
    }
    file_info(&r.vfs, &lstat(&r)?)
}

pub(super) fn list(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    if is_root(args)? {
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
    let r = vfs.resolve(str_arg(args, "path")?, FsOp::Read, call_arg(args))?;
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
        match std::fs::symlink_metadata(entry.path()) {
            // Removed since it was listed, or of an unsupported kind: not part of the listing.
            Ok(meta) => out.extend(file_info(&path, &meta).ok().map(|v| (name, v))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(FsError::io(&path, &e)),
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(Value::Array(out.into_iter().map(|(_, v)| v).collect()))
}

/// The whole content of one `writeFile`/`appendFile` (at most `MAX_CALL_BYTES`, the bridge's
/// cap), written under one authorization.
pub(super) fn write(vfs: &Vfs, args: &Value, bufs: &mut Bufs) -> Result<Value, FsError> {
    let data = args
        .get("data")
        .and_then(|v| bufs.take(v))
        .ok_or_else(|| FsError::invalid("data must be an attached buffer"))?;
    let append = bool_arg(args, "append");
    let r = vfs.resolve_unchecked(str_arg(args, "path")?)?;
    if r.shared().is_some() {
        return shared::write(vfs, &r, &data, append, call_arg(args));
    }
    vfs.authorize(&r, FsOp::Write, call_arg(args))?;
    let disk = r.disk()?;
    if let Some(parent) = disk.parent() {
        std::fs::create_dir_all(parent).map_err(|e| FsError::io(&r.vfs, &e))?;
    }
    let mut opts = OpenOptions::new();
    opts.create(true);
    if append {
        opts.append(true);
    } else {
        opts.write(true).truncate(true);
    }
    let mut file = open_nofollow(&mut opts, disk, &r.vfs)?;
    file.write_all(&data).map_err(|e| FsError::io(&r.vfs, &e))?;
    Ok(json!({}))
}

pub(super) fn truncate(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let size = uint_arg(args, "size")?;
    let r = vfs.resolve(str_arg(args, "path")?, FsOp::Write, call_arg(args))?;
    let file = open_nofollow(OpenOptions::new().write(true), r.disk()?, &r.vfs)?;
    file.set_len(size).map_err(|e| FsError::io(&r.vfs, &e))?;
    Ok(json!({}))
}

pub(super) fn flush(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let r = vfs.resolve(str_arg(args, "path")?, FsOp::Write, call_arg(args))?;
    // Opening a directory for writing fails with EISDIR.
    let file = open_nofollow(OpenOptions::new().read(true).write(true), r.disk()?, &r.vfs)?;
    file.sync_all().map_err(|e| FsError::io(&r.vfs, &e))?;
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

pub(super) fn rename(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    // Mount roots are refused before anything is authorized, and `to` before `from`.
    let from = vfs.resolve_unchecked(str_arg(args, "from")?)?;
    let to = vfs.resolve_unchecked(str_arg(args, "to")?)?;
    let (from_disk, to_disk) = (from.disk()?, to.disk()?);
    refuse_mount_root(&from)?;
    refuse_mount_root(&to)?;
    vfs.authorize(&to, FsOp::Write, call_arg(args))?;
    vfs.authorize(&from, FsOp::Write, call_arg(args))?;
    std::fs::rename(from_disk, to_disk).map_err(|e| FsError::io(&from.vfs, &e))?;
    Ok(json!({}))
}

pub(super) fn mkdir(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let recursive = bool_arg(args, "recursive");
    let r = vfs.resolve_unchecked(str_arg(args, "path")?)?;
    if r.shared().is_some() {
        return shared::mkdir(vfs, &r, recursive, call_arg(args));
    }
    let disk = r.disk()?;
    if recursive && is_dir(disk) {
        vfs.authorize(&r, FsOp::Read, call_arg(args))?;
        return Ok(json!({}));
    }
    vfs.authorize(&r, FsOp::Write, call_arg(args))?;
    let res = if recursive {
        std::fs::create_dir_all(disk)
    } else {
        std::fs::create_dir(disk)
    };
    res.map_err(|e| FsError::io(&r.vfs, &e))?;
    Ok(json!({}))
}

pub(super) fn remove(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let (recursive, force) = (bool_arg(args, "recursive"), bool_arg(args, "force"));
    let r = vfs.resolve_unchecked(str_arg(args, "path")?)?;
    if r.shared().is_some() {
        return shared::remove(vfs, &r, recursive, force, call_arg(args));
    }
    let disk = r.disk()?;
    refuse_mount_root(&r)?;
    vfs.authorize(&r, FsOp::Write, call_arg(args))?;
    let meta = match lstat(&r) {
        Ok(meta) => meta,
        Err(e) if force && e.code == "not_found" => return Ok(json!({})),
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
    match res {
        Err(e) if force && e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        res => res.map(|_| json!({})).map_err(|e| FsError::io(&r.vfs, &e)),
    }
}

pub(super) fn canonical(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    if is_root(args)? {
        return Ok(json!("/"));
    }
    // Symlinks are refused, so the normalized path of an existing entry is canonical.
    let r = vfs.resolve(str_arg(args, "path")?, FsOp::Read, call_arg(args))?;
    if r.shared().is_some() {
        return shared::canonical(vfs, &r);
    }
    lstat(&r)?;
    Ok(json!(r.vfs))
}

pub(super) fn exists(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    if is_root(args)? {
        return Ok(json!(true));
    }
    let r = match vfs.resolve(str_arg(args, "path")?, FsOp::Read, call_arg(args)) {
        // `/shared` without a provider.
        Err(e) if e.code == "not_found" => return Ok(json!(false)),
        r => r?,
    };
    if r.shared().is_some() {
        return shared::exists(vfs, &r);
    }
    match lstat(&r) {
        Ok(_) => Ok(json!(true)),
        Err(e) if e.code == "not_found" => Ok(json!(false)),
        Err(e) => Err(e),
    }
}

/// The optional string argument `name` used as part of a file name: no `/` or NUL.
fn name_part<'a>(args: &'a Value, name: &str, default: &'a str) -> Result<&'a str, FsError> {
    let s = args.get(name).and_then(Value::as_str).unwrap_or(default);
    if s.contains(['/', '\0']) || s.len() > 200 {
        return Err(FsError::invalid(format!(
            "{name} must be at most 200 bytes without '/' or NUL"
        )));
    }
    Ok(s)
}

pub(super) fn temp(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let dir = match str_arg(args, "kind")? {
        "dir" => true,
        "file" => false,
        k => return Err(FsError::invalid(format!("unknown temp kind {k:?}"))),
    };
    let prefix = name_part(args, "prefix", "tmp-")?;
    let suffix = if dir {
        ""
    } else {
        name_part(args, "suffix", "")?
    };
    let mut rand = [0u8; 8];
    getrandom::fill(&mut rand).map_err(|e| FsError::new("unknown", format!("random: {e}")))?;
    let rand: String = rand.iter().map(|b| format!("{b:02x}")).collect();
    let r = vfs.resolve(
        &format!("{TEMP_DIR}/{prefix}{rand}{suffix}"),
        FsOp::Write,
        call_arg(args),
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
