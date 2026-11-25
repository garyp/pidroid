//! `vfs_list_files`: Durable's `listFiles`, a bounded, gitignore-aware listing of everything
//! below a directory (ruling R-a).
//!
//! The walk is depth first, parents before their entries, siblings in byte order of their names.
//! `.git` is never listed. Symbolic links are listed as `symlink` and not followed; other kinds
//! and unreadable entries are skipped.
//!
//! Git rules follow `ignore::WalkBuilder` with `git_global(false)`, `git_exclude(true)` and
//! `require_git(true)`: `.gitignore` files and `.git/info/exclude` apply only inside a work tree
//! (a directory holding `.git`), the nearest `.gitignore` match wins over farther ones and over
//! `info/exclude`, and a nested work tree does not see the rules above it. The matchers are
//! `ignore::gitignore`, but the walk is our own: `WalkBuilder` reads ignore files and `.git`
//! markers in every host directory up to `/` and follows `.git` files (`gitdir:`) anywhere,
//! while here parents count only up to the mount root and every ignore file is read from
//! inside the VFS, without following symlinks.

use std::fs::OpenOptions;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ignore::gitignore::{Gitignore, GitignoreBuilder};
use serde_json::{json, Value};

use super::ops::{is_root, open_nofollow};
use super::{str_arg, uint_arg, FsError, Vfs};
use crate::broker::capability::FsOp;

/// `ListFilesOptions` defaults (pi-durable 1.6.0).
const DEFAULT_MAX_ENTRIES: u64 = 50_000;
const DEFAULT_MAX_BYTES: u64 = 4 << 20;
const DEFAULT_TIMEOUT_MS: u64 = 10_000;
/// "at most 15.9 MiB": larger `maxBytes` are clamped to it.
const MAX_BYTES_LIMIT: u64 = 16_672_358;
/// Ignore files longer than this are read only up to it.
const MAX_IGNORE_FILE_BYTES: u64 = 1 << 20;
/// Directories whose relative path is longer than this are listed but not entered.
const MAX_DESCEND_PATH_BYTES: usize = 4096;

/// The git rules of one directory on the walk's path.
struct Frame {
    gitignore: Gitignore,
    exclude: Gitignore,
    /// The directory holds `.git`: it is the root of a work tree.
    has_git: bool,
}

/// Lines of the regular file `p`, opened without following a symlink; `None` if unreadable.
fn read_rules(p: &Path) -> Option<String> {
    let file = open_nofollow(OpenOptions::new().read(true), p, "").ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    file.take(MAX_IGNORE_FILE_BYTES)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

/// A matcher rooted at `root` for the rules in file `p` (empty when it is missing or bad).
fn matcher(root: &Path, p: &Path) -> Gitignore {
    let Some(text) = read_rules(p) else {
        return Gitignore::empty();
    };
    let mut b = GitignoreBuilder::new(root);
    for line in text.lines() {
        // A bad pattern is skipped, as git does.
        let _ = b.add_line(None, line);
    }
    b.build().unwrap_or_else(|_| Gitignore::empty())
}

/// `true` if `p` is a directory itself, not a symlink to one.
fn plain_dir(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

fn frame(dir: &Path) -> Frame {
    let git = std::fs::symlink_metadata(dir.join(".git")).ok();
    // A `.git` file points elsewhere (`gitdir:`), and a symlinked `.git` or `.git/info` leads
    // out of the VFS: their exclude file is not read.
    let exclude = match &git {
        Some(m) if m.is_dir() && plain_dir(&dir.join(".git/info")) => {
            matcher(dir, &dir.join(".git/info/exclude"))
        }
        _ => Gitignore::empty(),
    };
    Frame {
        gitignore: matcher(dir, &dir.join(".gitignore")),
        exclude,
        has_git: git.is_some(),
    }
}

/// Whether git ignores `path` given the frames of its parent directories (outermost first).
fn ignored(frames: &[Frame], path: &Path, is_dir: bool) -> bool {
    if !frames.iter().any(|f| f.has_git) {
        return false;
    }
    let (mut gi, mut ex) = (ignore::Match::None, ignore::Match::None);
    for f in frames.iter().rev() {
        if gi.is_none() {
            gi = f.gitignore.matched(path, is_dir);
        }
        if ex.is_none() {
            ex = f.exclude.matched(path, is_dir);
        }
        if f.has_git {
            break;
        }
    }
    if gi.is_none() {
        ex.is_ignore()
    } else {
        gi.is_ignore()
    }
}

struct Walk<'a> {
    hidden: bool,
    exclude: &'a [String],
    max_entries: u64,
    max_bytes: u64,
    /// `None`: too far away to represent.
    deadline: Option<Instant>,
    /// `None` without `gitignore`.
    frames: Option<Vec<Frame>>,
    entries: Vec<Value>,
    bytes: u64,
    truncated: bool,
}

impl Walk<'_> {
    /// Lists `dir` (at relative path `rel`) and below; `false` once a bound ended the walk.
    fn walk(&mut self, dir: &Path, rel: &str) -> bool {
        let Ok(read) = std::fs::read_dir(dir) else {
            return true;
        };
        let mut children: Vec<(String, PathBuf)> = read
            .filter_map(Result::ok)
            .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
            .collect();
        children.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        for (name, path) in children {
            if self.deadline.is_some_and(|d| Instant::now() >= d) {
                self.truncated = true;
                return false;
            }
            if name == ".git"
                || (!self.hidden && name.starts_with('.'))
                || self.exclude.contains(&name)
            {
                continue;
            }
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            let ft = meta.file_type();
            let kind = if ft.is_file() {
                "file"
            } else if ft.is_dir() {
                "directory"
            } else if ft.is_symlink() {
                "symlink"
            } else {
                continue;
            };
            let is_dir = ft.is_dir();
            if let Some(frames) = &self.frames {
                if ignored(frames, &path, is_dir) {
                    continue;
                }
            }
            let entry = if rel.is_empty() {
                name
            } else {
                format!("{rel}/{name}")
            };
            let cost = entry.len() as u64 + 2;
            if self.entries.len() as u64 >= self.max_entries || self.bytes + cost > self.max_bytes {
                self.truncated = true;
                return false;
            }
            self.bytes += cost;
            self.entries.push(json!({ "path": entry, "kind": kind }));
            if is_dir && entry.len() <= MAX_DESCEND_PATH_BYTES {
                if let Some(frames) = &mut self.frames {
                    frames.push(frame(&path));
                }
                let more = self.walk(&path, &entry);
                if let Some(frames) = &mut self.frames {
                    frames.pop();
                }
                if !more {
                    return false;
                }
            }
        }
        true
    }
}

/// The optional bound `name`: absent or null gives `default`; otherwise a non-negative safe
/// integer.
fn bound(args: &Value, name: &str, default: u64) -> Result<u64, FsError> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(default),
        Some(_) => uint_arg(args, name),
    }
}

fn flag(args: &Value, name: &str) -> Result<bool, FsError> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(true),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(FsError::invalid(format!("{name} must be a boolean"))),
    }
}

pub(super) fn list_files(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let max_entries = bound(args, "maxEntries", DEFAULT_MAX_ENTRIES)?;
    let max_bytes = bound(args, "maxBytes", DEFAULT_MAX_BYTES)?.min(MAX_BYTES_LIMIT);
    let timeout_ms = bound(args, "timeoutMs", DEFAULT_TIMEOUT_MS)?;
    let (hidden, gitignore) = (flag(args, "hidden")?, flag(args, "gitignore")?);
    let exclude: Vec<String> = match args.get("exclude") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(names)) => names
            .iter()
            .map(|n| n.as_str().map(str::to_owned))
            .collect::<Option<_>>()
            .ok_or_else(|| FsError::invalid("exclude must be an array of names"))?,
        Some(_) => return Err(FsError::invalid("exclude must be an array of names")),
    };
    if is_root(args)? {
        // The four mounts carry separate grants; callers fall back to their own walk.
        return Err(FsError::new(
            "not_supported",
            "listFiles of / is not supported; list a mount",
        ));
    }
    // A deny or ask grant below the listed directory refuses the whole listing, checked before
    // `authorize` so a refusal spends no `Once` grant.
    let r = vfs.resolve_unchecked(str_arg(args, "path")?)?;
    vfs.check_below(&r, FsOp::Read)?;
    vfs.authorize(&r, FsOp::Read)?;
    let meta = std::fs::symlink_metadata(&r.disk).map_err(|e| FsError::io(&r.vfs, &e))?;
    if !meta.is_dir() {
        return Err(FsError::new(
            "not_directory",
            format!("{}: not a directory", r.vfs),
        ));
    }
    let frames = gitignore.then(|| {
        // Every directory from the mount root down to the listed one, for its parents' rules.
        let mut dir = vfs.mount_root(r.mount);
        let mut frames = vec![frame(&dir)];
        for seg in r.vfs[r.mount.as_str().len()..]
            .split('/')
            .filter(|s| !s.is_empty())
        {
            dir.push(seg);
            frames.push(frame(&dir));
        }
        frames
    });
    let mut walk = Walk {
        hidden,
        exclude: &exclude,
        max_entries,
        max_bytes,
        deadline: Instant::now().checked_add(Duration::from_millis(timeout_ms)),
        frames,
        entries: Vec::new(),
        bytes: 0,
        truncated: false,
    };
    walk.walk(&r.disk, "");
    Ok(json!({ "entries": walk.entries, "truncated": walk.truncated }))
}
