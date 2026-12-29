//! `/shared` (spec §7.4): the document trees the user picked, served by a [`SharedFs`] provider
//! (Android's Storage Access Framework on the device; [`DirSharedFs`] over plain directories in
//! tests). Each top-level directory of `/shared` is one tree.
//!
//! Paths follow the VFS rules and every operation is authorized with `fs:/shared:<op>` before
//! the provider is called, as on the other mounts. The provider gets the tree name and the
//! path's segments below it, already normalized: no segment is empty, `.`, `..` or holds `/`.
//!
//! Supported: `vfs_info`, `vfs_exists`, `vfs_list`, `vfs_open_reader`, `vfs_open_writer`,
//! `vfs_write` (create or replace), `vfs_mkdir`, `vfs_remove`, `vfs_canonical`. Everything else is
//! `not_supported` (see [`Resolved::disk`](super::Resolved::disk)). Trees are added and forgotten
//! by the user only: `/shared` and a tree's root cannot be written, created or removed.
//!
//! A document is written from a file in the staging folder ([`super::staging`]), in [`publish`]:
//! no provider replaces one in a single step, so the staged file is what remains when that fails.

use std::fs::File;
use std::io::Write;

use serde_json::{json, Value};

use super::staging::Staged;
use super::{FsError, Resolved, Vfs};
use crate::broker::capability::FsOp;
use crate::disk_space::Space;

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

/// A document ready to be filled ([`SharedFs::prepare`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    /// It was not there before.
    pub created: bool,
    /// The bytes it holds, which filling it frees.
    pub size: u64,
    /// The storage it is on, unless its provider does not tell.
    pub space: Option<Space>,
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
    /// The file, open for reading at its start. It may be a pipe.
    fn open(&self, tree: &str, rel: &[&str]) -> Result<File, FsError>;
    /// Finds the file that [`fill`](SharedFs::fill) then overwrites, or creates it empty; its
    /// parent must exist. Nothing of a file that exists is lost.
    fn prepare(&self, tree: &str, rel: &[&str]) -> Result<Prepared, FsError>;
    /// Replaces the content of the prepared file with all of `from`, whose position is its start.
    fn fill(&self, tree: &str, rel: &[&str], from: &File) -> Result<(), FsError>;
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

fn is_directory(r: &Resolved) -> FsError {
    FsError::new("is_directory", format!("{}: is a directory", r.vfs))
}

/// The location of `r` in its tree and its `stat`; `/shared` itself is `is_directory`.
fn located<'a>(
    vfs: &'a Vfs,
    r: &'a Resolved,
) -> Result<(&'a dyn SharedFs, &'a str, Vec<&'a str>, SharedStat), FsError> {
    let (p, at) = parts(vfs, r)?;
    let SharedAt::In { tree, rel } = at else {
        return Err(is_directory(r));
    };
    let rel = segs(rel);
    let stat = p.stat(tree, &rel)?;
    Ok((p, tree, rel, stat))
}

/// Whether `r` (already authorized) is a file; `not_found` when nothing is there.
pub(super) fn is_file(vfs: &Vfs, r: &Resolved) -> Result<bool, FsError> {
    Ok(located(vfs, r)?.3.kind == SharedKind::File)
}

/// `/shared` and the trees' roots are never written; nothing is asked of the provider.
pub(super) fn refuse_unwritable(vfs: &Vfs, r: &Resolved) -> Result<(), FsError> {
    refuse_tree_root(r, parts(vfs, r)?.1)
}

/// The file at `r` (already authorized), which can be read by offset, and its mtime.
pub(super) fn open(vfs: &Vfs, r: &Resolved) -> Result<(File, u64), FsError> {
    let (p, tree, rel, stat) = located(vfs, r)?;
    if stat.kind == SharedKind::Dir {
        return Err(is_directory(r));
    }
    let file = p.open(tree, &rel)?;
    Ok((vfs.seekable(&r.vfs, file, stat.size)?, stat.mtime_ms))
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
    // A path that cannot be written is found before anything is staged.
    if matches!(p.stat(tree, &segs(rel)), Ok(s) if s.kind == SharedKind::Dir) {
        return Err(is_directory(r));
    }
    let staged = vfs.stage(&r.vfs, false)?;
    {
        let _room = vfs.claim(&r.vfs, data.len() as u64)?;
        (&*staged.file)
            .write_all(data)
            .map_err(|e| FsError::io(&r.vfs, &e))?;
    }
    publish(vfs, r, staged)?;
    Ok(json!({}))
}

/// Replaces the document at `r` (already authorized), or creates it, with the content of `staged`.
/// Room for it is looked for before anything is lost, and a new document that fails is removed.
/// When replacing one fails, or the app ends meanwhile, `staged` is kept ([`Vfs::keep`]).
pub(super) fn publish(vfs: &Vfs, r: &Resolved, staged: Staged) -> Result<(), FsError> {
    let (p, at) = parts(vfs, r)?;
    refuse_tree_root(r, at)?;
    let SharedAt::In { tree, rel } = at else {
        unreachable!("refused above")
    };
    let rel = segs(rel);
    let io = |e: std::io::Error| FsError::io(&r.vfs, &e);
    let size = staged.len().map_err(io)?;
    let prepared = p.prepare(tree, &rel).map_err(|e| storage_full(&r.vfs, e))?;
    let undo = |e: FsError| {
        if prepared.created {
            if let Err(e) = p.remove(tree, &rel, false) {
                log::warn!(target: "pidroid::vfs", "cannot remove the unfinished {}: {}", r.vfs, e.message);
            }
        }
        e
    };
    // Emptying the document frees what it holds.
    let more = size.saturating_sub(prepared.size);
    let _room = match prepared.space {
        // The phone's own storage, where PiDroid's reserve counts.
        Some(s) if vfs.is_own_storage(s) => Some(vfs.claim(&r.vfs, more).map_err(undo)?),
        Some(s) if s.free < more => return Err(undo(FsError::storage_full(&r.vfs))),
        _ => None,
    };
    staged.rewind().map_err(|e| undo(io(e)))?;
    if !prepared.created {
        staged.mark(&r.vfs).map_err(io)?;
    }
    let Err(e) = p.fill(tree, &rel, &staged.file) else {
        return Ok(());
    };
    let e = storage_full(&r.vfs, e);
    if prepared.created {
        return Err(undo(e));
    }
    let kept = match vfs.keep(staged, &r.vfs) {
        Ok(at) => format!("its new content is in {at}"),
        Err(e) => {
            log::error!(target: "pidroid::vfs", "cannot keep the new content of {}: {e}", r.vfs);
            "PiDroid tries to save its new content at the next start".to_string()
        }
    };
    // The cause stays last: full storage is recognised by the message's ending.
    Err(FsError::new(
        e.code,
        format!("{}: it may be damaged, {kept}. {}", r.vfs, e.message),
    ))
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
            Err(e) if e.code == "not_found" => {
                p.mkdir(tree, prefix).map_err(|e| storage_full(&r.vfs, e))?
            }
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
    use std::fs::{File, OpenOptions};
    use std::path::PathBuf;
    use std::sync::Mutex;

    use super::super::ops::open_nofollow;
    use super::super::path::validated_path;
    use super::{valid_name, FsError, Prepared, SharedEntry, SharedFs, SharedKind, SharedStat, Space};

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

        /// A provider's own failure with `message`, for a [`SharedFs`] of a test.
        pub fn failed(&self, message: &str) -> FsError {
            FsError::new("unknown", message)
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

        fn open(&self, tree: &str, rel: &[&str]) -> Result<File, FsError> {
            open_nofollow(
                OpenOptions::new().read(true),
                &self.path(tree, rel)?,
                &Self::shown(tree, rel),
            )
        }

        fn prepare(&self, tree: &str, rel: &[&str]) -> Result<Prepared, FsError> {
            let shown = Self::shown(tree, rel);
            let p = self.path(tree, rel)?;
            let created = std::fs::symlink_metadata(&p).is_err();
            let file = open_nofollow(
                OpenOptions::new().write(true).create(true).truncate(false),
                &p,
                &shown,
            )?;
            let meta = file.metadata().map_err(|e| FsError::io(&shown, &e))?;
            Ok(Prepared {
                created,
                size: meta.len(),
                space: Space::of(&file).ok(),
            })
        }

        fn fill(&self, tree: &str, rel: &[&str], mut from: &File) -> Result<(), FsError> {
            let shown = Self::shown(tree, rel);
            let mut file = open_nofollow(
                OpenOptions::new().write(true).truncate(true),
                &self.path(tree, rel)?,
                &shown,
            )?;
            std::io::copy(&mut from, &mut file)
                .map(|_| ())
                .map_err(|e| FsError::io(&shown, &e))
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
