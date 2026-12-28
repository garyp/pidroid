//! `/shared` (spec §7.4): the document trees the user picked, served by a [`SharedFs`] provider
//! (Android's Storage Access Framework on the device; [`DirSharedFs`] over plain directories in
//! tests). Each top-level directory of `/shared` is one tree.
//!
//! Paths follow the VFS rules and every operation is authorized with `fs:/shared:<op>` before
//! the provider is called, as on the other mounts. The provider gets the tree name and the
//! path's segments below it, already normalized: no segment is empty, `.`, `..` or holds `/`.
//!
//! Supported: `vfs_info`, `vfs_exists`, `vfs_list`, `vfs_open_reader` (the whole file is read at
//! once, at most [`MAX_SHARED_READ`] bytes), `vfs_write` (create or replace), `vfs_mkdir`,
//! `vfs_remove`, `vfs_canonical`. Everything else is `not_supported` (see
//! [`Resolved::disk`](super::Resolved::disk)). Trees are added and forgotten by the user only:
//! `/shared` and a tree's root cannot be written, created or removed.

use serde_json::{json, Value};

use super::readers::MemoryReservation;
use super::{FsError, Resolved, Vfs};
use crate::broker::capability::FsOp;

/// The most bytes `vfs_open_reader` reads from a `/shared` file.
pub(crate) const MAX_SHARED_READ: u64 = 32 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SharedKind {
    File,
    Dir,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedStat {
    pub kind: SharedKind,
    pub size: u64,
    pub mtime_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedEntry {
    pub name: String,
    pub stat: SharedStat,
}

/// A provider of `/shared`. `tree` names one of [`trees`](SharedFs::trees); `rel` is the path's
/// segments below the tree (empty for the tree's root), already validated. A name that matches
/// two children of one directory is `invalid` with a message containing `ambiguous`, never
/// resolved to either. Every implementer is in this crate ([`FsError`]'s constructors are
/// crate-private).
pub trait SharedFs: Send + Sync {
    /// The trees' names.
    fn trees(&self) -> Vec<String>;
    fn stat(&self, tree: &str, rel: &[&str]) -> Result<SharedStat, FsError>;
    fn list(&self, tree: &str, rel: &[&str]) -> Result<Vec<SharedEntry>, FsError>;
    /// The whole file; over `max` bytes, `invalid` with `LimitExceeded`.
    fn read(&self, tree: &str, rel: &[&str], max: u64) -> Result<Vec<u8>, FsError>;
    /// Creates or replaces a file; its parent must exist.
    fn write(&self, tree: &str, rel: &[&str], bytes: &[u8]) -> Result<(), FsError>;
    /// Creates one directory; its parent must exist.
    fn mkdir(&self, tree: &str, rel: &[&str]) -> Result<(), FsError>;
    /// Removes a file, or a directory with `recursive` (`is_directory` without it).
    fn remove(&self, tree: &str, rel: &[&str], recursive: bool) -> Result<(), FsError>;
}

/// Where a `/shared` path points.
pub(crate) enum SharedAt {
    /// `/shared` itself: the list of trees.
    Root,
    /// `rel` (segments) below the root of tree `tree`.
    In { tree: String, rel: Vec<String> },
}

impl SharedAt {
    /// The location of `rel` (the normalized path below `/shared`, `/`-separated).
    pub(crate) fn new(rel: &str) -> Self {
        let mut segs = rel.split('/').filter(|s| !s.is_empty()).map(str::to_owned);
        match segs.next() {
            None => Self::Root,
            Some(tree) => Self::In {
                tree,
                rel: segs.collect(),
            },
        }
    }
}

use super::path::valid_segment as valid_name;

fn stat_json(vfs: &str, s: &SharedStat) -> Value {
    json!({
        "name": super::vfs_name(vfs),
        "path": vfs,
        "kind": match s.kind { SharedKind::File => "file", SharedKind::Dir => "directory" },
        "size": s.size,
        "mtimeMs": s.mtime_ms,
    })
}

fn dir_json(vfs: &str) -> Value {
    stat_json(
        vfs,
        &SharedStat {
            kind: SharedKind::Dir,
            size: 0,
            mtime_ms: 0,
        },
    )
}

/// The `FileInfo` of a reader's in-memory content.
pub(crate) fn reader_info(vfs: &str, size: usize, mtime_ms: u64) -> Value {
    stat_json(
        vfs,
        &SharedStat {
            kind: SharedKind::File,
            size: size as u64,
            mtime_ms,
        },
    )
}

/// The provider and the location of `r`.
fn parts<'a>(vfs: &'a Vfs, r: &'a Resolved) -> Result<(&'a dyn SharedFs, &'a SharedAt), FsError> {
    match (&vfs.shared, r.shared()) {
        (Some(p), Some(at)) => Ok((p.as_ref(), at)),
        _ => Err(FsError::not_found(format!("{}: no such directory", r.vfs))),
    }
}

/// `(mtime_ms, size)` of the file at `r` (already authorized), from the provider's stat.
pub(super) fn file_stamp(vfs: &Vfs, r: &Resolved) -> Result<(u64, u64), FsError> {
    let (p, at) = parts(vfs, r)?;
    let SharedAt::In { tree, rel } = at else {
        return Err(FsError::new(
            "is_directory",
            format!("{}: is a directory", r.vfs),
        ));
    };
    let s = p.stat(tree, &segs(rel))?;
    Ok((s.mtime_ms, s.size))
}

fn segs(rel: &[String]) -> Vec<&str> {
    rel.iter().map(String::as_str).collect()
}

fn refuse_tree_root(r: &Resolved, at: &SharedAt) -> Result<(), FsError> {
    match at {
        SharedAt::In { rel, .. } if !rel.is_empty() => Ok(()),
        _ => Err(FsError::permission_denied(format!(
            "{}: trees are added and removed by the user",
            r.vfs
        ))),
    }
}

/// `stat` of `at`; `/shared` is a synthetic directory.
fn stat(p: &dyn SharedFs, at: &SharedAt) -> Result<SharedStat, FsError> {
    match at {
        SharedAt::Root => Ok(SharedStat {
            kind: SharedKind::Dir,
            size: 0,
            mtime_ms: 0,
        }),
        SharedAt::In { tree, rel } => p.stat(tree, &segs(rel)),
    }
}

/// `vfs_info` (already authorized).
pub(super) fn info(vfs: &Vfs, r: &Resolved) -> Result<Value, FsError> {
    let (p, at) = parts(vfs, r)?;
    Ok(stat_json(&r.vfs, &stat(p, at)?))
}

/// `vfs_exists` (already authorized).
pub(super) fn exists(vfs: &Vfs, r: &Resolved) -> Result<Value, FsError> {
    let (p, at) = parts(vfs, r)?;
    match stat(p, at) {
        Ok(_) => Ok(json!(true)),
        Err(e) if e.code == "not_found" => Ok(json!(false)),
        Err(e) => Err(e),
    }
}

/// `vfs_canonical` (already authorized).
pub(super) fn canonical(vfs: &Vfs, r: &Resolved) -> Result<Value, FsError> {
    let (p, at) = parts(vfs, r)?;
    stat(p, at)?;
    Ok(json!(r.vfs))
}

/// `vfs_list` (already authorized): the trees at `/shared`, sorted by name.
pub(super) fn list(vfs: &Vfs, r: &Resolved) -> Result<Value, FsError> {
    let (p, at) = parts(vfs, r)?;
    let mut out: Vec<(String, Value)> = match at {
        SharedAt::Root => p
            .trees()
            .into_iter()
            .filter(|t| valid_name(t))
            .map(|t| {
                let v = dir_json(&format!("/shared/{t}"));
                (t, v)
            })
            .collect(),
        SharedAt::In { tree, rel } => p
            .list(tree, &segs(rel))?
            .into_iter()
            // A name that cannot be a path segment cannot be named through the VFS.
            .filter(|e| valid_name(&e.name))
            .map(|e| {
                let v = stat_json(&format!("{}/{}", r.vfs, e.name), &e.stat);
                (e.name, v)
            })
            .collect(),
    };
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(Value::Array(out.into_iter().map(|(_, v)| v).collect()))
}

/// A whole-file read (already authorized) of at most `max` bytes (and at most
/// [`MAX_SHARED_READ`]): the file, its mtime and, with `reserve`, its
/// [`MemoryReservation`] of the `/shared` reader budget.
///
/// The amount read is decided before the provider reads: the stated size, or `max` when the
/// provider states none (SAF reports 0 for an unknown size). With `reserve`, that amount is
/// reserved first (`LimitExceeded` when the budget has no room), and the provider is never
/// asked for more than it: a file larger than it is `LimitExceeded` (`… is larger than …`).
pub(super) fn read(
    vfs: &Vfs,
    r: &Resolved,
    max: u64,
    reserve: bool,
) -> Result<(Vec<u8>, u64, Option<MemoryReservation>), FsError> {
    let max = max.min(MAX_SHARED_READ);
    let too_large = |limit: u64| {
        FsError::invalid(format!(
            "LimitExceeded: {} is larger than {limit} bytes",
            r.vfs
        ))
    };
    let (p, at) = parts(vfs, r)?;
    let SharedAt::In { tree, rel } = at else {
        return Err(FsError::new(
            "is_directory",
            format!("{}: is a directory", r.vfs),
        ));
    };
    let s = p.stat(tree, &segs(rel))?;
    if s.kind == SharedKind::Dir {
        return Err(FsError::new(
            "is_directory",
            format!("{}: is a directory", r.vfs),
        ));
    }
    if s.size > max {
        return Err(too_large(max));
    }
    let amount = if s.size == 0 { max } else { s.size };
    let reserved = if reserve {
        Some(vfs.handles().reserve_memory(amount)?)
    } else {
        None
    };
    let bytes = p.read(tree, &segs(rel), amount)?;
    // The limit holds even for a provider that returns more than it was asked for.
    if bytes.len() as u64 > amount {
        return Err(too_large(amount));
    }
    Ok((bytes, s.mtime_ms, reserved))
}

/// Whether `e` is [`read`]'s refusal of a file over its limit (not of the reader budget).
pub(super) fn is_too_large(e: &FsError) -> bool {
    e.message.starts_with("LimitExceeded") && e.message.contains(" is larger than ")
}

/// `e`, or [`FsError::storage_full`] when it is Android's account of a full disk: a provider's
/// failure arrives as the text of its exception.
pub(super) fn storage_full(vfs: &str, e: FsError) -> FsError {
    if e.message.contains("ENOSPC") {
        return FsError::storage_full(vfs);
    }
    e
}

/// `vfs_write` (not yet authorized): create or replace; `append` is `not_supported`.
pub(super) fn write(
    vfs: &Vfs,
    r: &Resolved,
    data: &[u8],
    append: bool,
    call: Option<&str>,
) -> Result<Value, FsError> {
    let (p, at) = parts(vfs, r)?;
    if append {
        return Err(FsError::not_supported(format!(
            "{}: appending is not supported on /shared",
            r.vfs
        )));
    }
    refuse_tree_root(r, at)?;
    vfs.authorize(r, FsOp::Write, call)?;
    let SharedAt::In { tree, rel } = at else {
        unreachable!("refused above")
    };
    p.write(tree, &segs(rel), data)
        .map_err(|e| storage_full(&r.vfs, e))?;
    Ok(json!({}))
}

/// `vfs_mkdir` (not yet authorized). An existing directory with `recursive` needs only read;
/// otherwise each missing directory is created under one `write` authorization.
pub(super) fn mkdir(
    vfs: &Vfs,
    r: &Resolved,
    recursive: bool,
    call: Option<&str>,
) -> Result<Value, FsError> {
    let (p, at) = parts(vfs, r)?;
    // An existing directory needs only read, checked before the provider is asked about it.
    if recursive {
        vfs.authorize(r, FsOp::Read, call)?;
        if stat(p, at).is_ok_and(|s| s.kind == SharedKind::Dir) {
            return Ok(json!({}));
        }
    }
    refuse_tree_root(r, at)?;
    vfs.authorize(r, FsOp::Write, call)?;
    let SharedAt::In { tree, rel } = at else {
        unreachable!("refused above")
    };
    let rel = segs(rel);
    if !recursive {
        p.mkdir(tree, &rel).map_err(|e| storage_full(&r.vfs, e))?;
        return Ok(json!({}));
    }
    for i in 1..=rel.len() {
        let prefix = &rel[..i];
        match p.stat(tree, prefix) {
            Ok(s) if s.kind == SharedKind::Dir => {}
            Ok(_) => {
                return Err(FsError::new(
                    "not_directory",
                    format!("/shared/{tree}/{}: not a directory", prefix.join("/")),
                ))
            }
            Err(e) if e.code == "not_found" => p
                .mkdir(tree, prefix)
                .map_err(|e| storage_full(&r.vfs, e))?,
            Err(e) => return Err(e),
        }
    }
    Ok(json!({}))
}

/// `vfs_remove` (not yet authorized).
pub(super) fn remove(
    vfs: &Vfs,
    r: &Resolved,
    recursive: bool,
    force: bool,
    call: Option<&str>,
) -> Result<Value, FsError> {
    let (p, at) = parts(vfs, r)?;
    refuse_tree_root(r, at)?;
    // The kind is not looked up before the call is authorized, so every recursive remove asks
    // for the contents.
    vfs.authorize_taking(r, recursive, call)?;
    let SharedAt::In { tree, rel } = at else {
        unreachable!("refused above")
    };
    match p.remove(tree, &segs(rel), recursive) {
        Err(e) if force && e.code == "not_found" => Ok(json!({})),
        res => res.map(|()| json!({})),
    }
}

#[cfg(feature = "test-hooks")]
pub use dir::DirSharedFs;

#[cfg(feature = "test-hooks")]
mod dir {
    use std::fs::OpenOptions;
    use std::io::{Read, Write};
    use std::path::PathBuf;
    use std::sync::Mutex;

    use super::super::ops::open_nofollow;
    use super::super::path::validated_path;
    use super::{valid_name, FsError, SharedEntry, SharedFs, SharedKind, SharedStat};

    /// Test-only: a [`SharedFs`] whose trees are plain directories. Symlinks are refused as on
    /// the disk mounts. [`debug_duplicate`](Self::debug_duplicate) makes a name appear twice in
    /// its directory, as two SAF documents with one display name do.
    #[derive(Default)]
    pub struct DirSharedFs {
        trees: Mutex<Vec<(String, PathBuf)>>,
        /// `(tree, directory below it, name)`.
        dups: Mutex<Vec<(String, String, String)>>,
    }

    impl DirSharedFs {
        pub fn new() -> Self {
            Self::default()
        }

        /// Adds tree `name` over directory `dir`.
        pub fn add_tree(&self, name: &str, dir: PathBuf) {
            lock(&self.trees).push((name.to_owned(), dir));
        }

        /// Makes listings of directory `rel_dir` (`/`-separated, `""` for the root) of `tree`
        /// show `name` twice, and lookups through it ambiguous.
        pub fn debug_duplicate(&self, tree: &str, rel_dir: &str, name: &str) {
            lock(&self.dups).push((tree.to_owned(), rel_dir.to_owned(), name.to_owned()));
        }

        fn is_dup(&self, tree: &str, dir: &[&str], name: &str) -> bool {
            let dir = dir.join("/");
            lock(&self.dups)
                .iter()
                .any(|(t, d, n)| t == tree && *d == dir && n == name)
        }

        /// The display path of `rel` in `tree`, for messages.
        fn shown(tree: &str, rel: &[&str]) -> String {
            let mut s = format!("/shared/{tree}");
            for seg in rel {
                s.push('/');
                s.push_str(seg);
            }
            s
        }

        /// The on-disk path of `rel` in `tree`: unknown trees are `not_found`, a duplicated
        /// name on the way `invalid`, symlinks `permission_denied`.
        fn path(&self, tree: &str, rel: &[&str]) -> Result<PathBuf, FsError> {
            let shown = Self::shown(tree, rel);
            if let Some(bad) = rel.iter().find(|s| !valid_name(s)) {
                return Err(FsError::invalid(format!("{shown}: bad segment {bad:?}")));
            }
            let root = lock(&self.trees)
                .iter()
                .find(|(t, _)| t == tree)
                .map(|(_, d)| d.clone())
                .ok_or_else(|| FsError::not_found(format!("{shown}: no such tree")))?;
            for i in 0..rel.len() {
                if self.is_dup(tree, &rel[..i], rel[i]) {
                    return Err(FsError::invalid(format!(
                        "{shown}: ambiguous name {:?}",
                        rel[i]
                    )));
                }
            }
            validated_path(&root, &rel.join("/"))
        }

        fn stat_path(p: &std::path::Path, shown: &str) -> Result<SharedStat, FsError> {
            let meta = std::fs::symlink_metadata(p).map_err(|e| FsError::io(shown, &e))?;
            let kind = if meta.is_file() {
                SharedKind::File
            } else if meta.is_dir() {
                SharedKind::Dir
            } else {
                return Err(FsError::invalid(format!("{shown}: unsupported file type")));
            };
            let mtime_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_millis() as u64);
            Ok(SharedStat {
                kind,
                size: if kind == SharedKind::File {
                    meta.len()
                } else {
                    0
                },
                mtime_ms,
            })
        }
    }

    fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        m.lock().unwrap_or_else(|e| e.into_inner())
    }

    impl SharedFs for DirSharedFs {
        fn trees(&self) -> Vec<String> {
            lock(&self.trees).iter().map(|(t, _)| t.clone()).collect()
        }

        fn stat(&self, tree: &str, rel: &[&str]) -> Result<SharedStat, FsError> {
            Self::stat_path(&self.path(tree, rel)?, &Self::shown(tree, rel))
        }

        fn list(&self, tree: &str, rel: &[&str]) -> Result<Vec<SharedEntry>, FsError> {
            let shown = Self::shown(tree, rel);
            let dir =
                std::fs::read_dir(self.path(tree, rel)?).map_err(|e| FsError::io(&shown, &e))?;
            let mut out = Vec::new();
            for entry in dir {
                let entry = entry.map_err(|e| FsError::io(&shown, &e))?;
                let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                // Removed since listed, or a symlink or other kind: not part of the listing.
                let Ok(stat) = Self::stat_path(&entry.path(), &shown) else {
                    continue;
                };
                if self.is_dup(tree, rel, &name) {
                    out.push(SharedEntry {
                        name: name.clone(),
                        stat: stat.clone(),
                    });
                }
                out.push(SharedEntry { name, stat });
            }
            Ok(out)
        }

        fn read(&self, tree: &str, rel: &[&str], max: u64) -> Result<Vec<u8>, FsError> {
            let shown = Self::shown(tree, rel);
            let file = open_nofollow(
                OpenOptions::new().read(true),
                &self.path(tree, rel)?,
                &shown,
            )?;
            let mut out = Vec::new();
            file.take(max + 1)
                .read_to_end(&mut out)
                .map_err(|e| FsError::io(&shown, &e))?;
            if out.len() as u64 > max {
                return Err(FsError::invalid(format!(
                    "LimitExceeded: {shown} is larger than {max} bytes"
                )));
            }
            Ok(out)
        }

        fn write(&self, tree: &str, rel: &[&str], bytes: &[u8]) -> Result<(), FsError> {
            let shown = Self::shown(tree, rel);
            let p = self.path(tree, rel)?;
            let mut file = open_nofollow(
                OpenOptions::new().write(true).create(true).truncate(true),
                &p,
                &shown,
            )?;
            file.write_all(bytes).map_err(|e| FsError::io(&shown, &e))
        }

        fn mkdir(&self, tree: &str, rel: &[&str]) -> Result<(), FsError> {
            let shown = Self::shown(tree, rel);
            std::fs::create_dir(self.path(tree, rel)?).map_err(|e| FsError::io(&shown, &e))
        }

        fn remove(&self, tree: &str, rel: &[&str], recursive: bool) -> Result<(), FsError> {
            let shown = Self::shown(tree, rel);
            let p = self.path(tree, rel)?;
            let meta = std::fs::symlink_metadata(&p).map_err(|e| FsError::io(&shown, &e))?;
            let res = if !meta.is_dir() {
                std::fs::remove_file(&p)
            } else if recursive {
                std::fs::remove_dir_all(&p)
            } else {
                return Err(FsError::new(
                    "is_directory",
                    format!("{shown}: is a directory (remove it with recursive)"),
                ));
            };
            res.map_err(|e| FsError::io(&shown, &e))
        }
    }
}
