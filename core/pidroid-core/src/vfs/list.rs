//! `vfs_list_files`: Durable's `listFiles`, a bounded, gitignore-aware listing of everything
//! below a directory (ruling R-a).
//!
//! The walk is depth first, parents before their entries, siblings in byte order of their names.
//! `.git` and the job root ([`crate::broker::JOB_ROOT`]) are never listed. Symbolic links are listed as `symlink` and not followed; other kinds
//! are skipped. A directory the walk cannot go into because its path is too long makes the
//! listing `truncated`. What could not be read, and names that are not UTF-8, are left out and
//! reported as `notSearched` (the shape of `grep`'s, in the extensions guide).
//!
//! Git rules follow `ignore::WalkBuilder` with `git_global(false)`, `git_exclude(true)` and
//! `require_git(true)`: `.gitignore` files and `.git/info/exclude` apply only inside a work tree
//! (a directory holding `.git`), the nearest `.gitignore` match wins over farther ones and over
//! `info/exclude`, and a nested work tree does not see the rules above it. The matchers are
//! `ignore::gitignore`, but the walk is our own: `WalkBuilder` reads ignore files and `.git`
//! markers in every host directory up to `/` and follows `.git` files (`gitdir:`) anywhere,
//! while here parents count only up to the mount root and every ignore file is read from
//! inside the VFS, without following symlinks.

use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ignore::gitignore::{Gitignore, GitignoreBuilder};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::ops::{is_root, open_nofollow};
use super::{parse_args, FsError, PathArgs, Vfs};
use crate::broker::capability::{FsOp, Mount};
use crate::broker::JOB_ROOT;
use crate::host_args::opt_safe_uint;

/// `ListFilesOptions` defaults (pi-durable 1.6.1).
const DEFAULT_MAX_ENTRIES: u64 = 50_000;
const DEFAULT_MAX_BYTES: u64 = 4 << 20;
const DEFAULT_TIMEOUT_MS: u64 = 10_000;
/// "at most 15.9 MiB": larger `maxBytes` are clamped to it.
const MAX_BYTES_LIMIT: u64 = 16_672_358;
/// Ignore files longer than this are read only up to it.
const MAX_IGNORE_FILE_BYTES: u64 = 1 << 20;
/// Directories whose relative path is longer than this are listed but not entered.
const MAX_DESCEND_PATH_BYTES: usize = 4096;
/// Paths left out that are named; the rest are counted. They reach the model's context.
const MAX_NAMED_LEFT_OUT: usize = 10;

/// The folders and files the walk left out.
#[derive(Default, Serialize)]
struct LeftOut {
    count: u64,
    /// The first of them: `path` relative to the listed directory (`.` itself), and `reason`,
    /// `unreadable` or `name` (not UTF-8, shown with U+FFFD).
    files: Vec<Value>,
}

impl LeftOut {
    fn add(&mut self, rel: &str, reason: &str) {
        self.count += 1;
        if self.files.len() < MAX_NAMED_LEFT_OUT {
            let path = if rel.is_empty() { "." } else { rel };
            self.files.push(json!({ "path": path, "reason": reason }));
        }
    }

    /// Records `e`, met at `rel`: a path too long to name cuts the listing short instead
    /// (returns `true`), and one that went away during the walk is not missing from it.
    fn failed(&mut self, rel: &str, e: &std::io::Error) -> bool {
        if too_long(e) {
            return true;
        }
        if e.kind() != std::io::ErrorKind::NotFound {
            self.add(rel, "unreadable");
        }
        false
    }
}

/// The git rules of one directory on the walk's path.
struct Frame {
    gitignore: Gitignore,
    exclude: Gitignore,
    /// The directory holds `.git`: it is the root of a work tree.
    has_git: bool,
}

/// Whether `e` says the path is too long to name.
fn too_long(e: &std::io::Error) -> bool {
    e.raw_os_error() == Some(libc::ENAMETOOLONG)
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
    /// The job root on disk ([`JOB_ROOT`]), which no walk from outside it enters.
    skip: PathBuf,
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
    left: LeftOut,
}

impl Walk<'_> {
    /// Lists `dir` (at relative path `rel`) and below; `false` once a bound ended the walk.
    fn walk(&mut self, dir: &Path, rel: &str) -> bool {
        let read = match std::fs::read_dir(dir) {
            Ok(read) => read,
            Err(e) => {
                self.truncated |= self.left.failed(rel, &e);
                return true;
            }
        };
        let mut children: Vec<(OsString, PathBuf)> = Vec::new();
        let mut unread = None;
        for entry in read {
            match entry {
                Ok(entry) => children.push((entry.file_name(), entry.path())),
                Err(e) => unread = Some(e),
            }
        }
        if let Some(e) = unread {
            self.truncated |= self.left.failed(rel, &e);
        }
        children.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        for (os_name, path) in children {
            if self.deadline.is_some_and(|d| Instant::now() >= d) {
                self.truncated = true;
                return false;
            }
            let name = os_name.to_string_lossy();
            if path == self.skip
                || name == ".git"
                || (!self.hidden && name.starts_with('.'))
                || self.exclude.iter().any(|x| x.as_str() == name)
            {
                continue;
            }
            let entry = if rel.is_empty() {
                name.into_owned()
            } else {
                format!("{rel}/{name}")
            };
            let meta = match std::fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(e) => {
                    self.truncated |= self.left.failed(&entry, &e);
                    continue;
                }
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
            if os_name.to_str().is_none() {
                self.left.add(&entry, "name");
                continue;
            }
            let cost = entry.len() as u64 + 2;
            if self.entries.len() as u64 >= self.max_entries || self.bytes + cost > self.max_bytes {
                self.truncated = true;
                return false;
            }
            self.bytes += cost;
            self.entries.push(json!({ "path": entry, "kind": kind }));
            if is_dir && entry.len() > MAX_DESCEND_PATH_BYTES {
                self.truncated = true;
            } else if is_dir {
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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListFilesArgs {
    #[serde(flatten)]
    at: PathArgs,
    /// The bounds: absent or null gives the default; otherwise a non-negative safe integer.
    #[serde(default, deserialize_with = "opt_safe_uint")]
    max_entries: Option<u64>,
    #[serde(default, deserialize_with = "opt_safe_uint")]
    max_bytes: Option<u64>,
    #[serde(default, deserialize_with = "opt_safe_uint")]
    timeout_ms: Option<u64>,
    /// Absent or null: `true`.
    hidden: Option<bool>,
    gitignore: Option<bool>,
    /// Names to leave out; absent or null: none.
    exclude: Option<Vec<String>>,
    /// PiDroid's addition (fs-search): only entries whose relative path matches this glob
    /// ([`super::glob::Glob`]) are returned. The bounds still count every entry walked.
    glob: Option<String>,
}

pub(super) fn list_files(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let a: ListFilesArgs = parse_args(args)?;
    let max_entries = a.max_entries.unwrap_or(DEFAULT_MAX_ENTRIES);
    let max_bytes = a
        .max_bytes
        .unwrap_or(DEFAULT_MAX_BYTES)
        .min(MAX_BYTES_LIMIT);
    let timeout_ms = a.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS);
    let (hidden, gitignore) = (a.hidden.unwrap_or(true), a.gitignore.unwrap_or(true));
    let exclude = a.exclude.unwrap_or_default();
    // Compiled first: a bad glob fails before any walk.
    let glob = a.glob.as_deref().map(super::glob::Glob::new).transpose()?;
    if is_root(&a.at.path)? {
        // The mounts carry separate grants; callers fall back to their own walk.
        return Err(FsError::new(
            "not_supported",
            "listFiles of / is not supported; list a mount",
        ));
    }
    let r = vfs.resolve(&a.at.path, FsOp::Read, a.at.call.as_deref())?;
    let disk = r.disk()?;
    let meta = std::fs::symlink_metadata(disk).map_err(|e| FsError::io(&r.vfs, &e))?;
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
        skip: vfs
            .mount_root(Mount::Workspace)
            .join(&JOB_ROOT["/workspace/".len()..]),
        hidden,
        exclude: &exclude,
        max_entries,
        max_bytes,
        deadline: Instant::now().checked_add(Duration::from_millis(timeout_ms)),
        frames,
        entries: Vec::new(),
        bytes: 0,
        truncated: false,
        left: LeftOut::default(),
    };
    walk.walk(disk, "");
    if let Some(g) = &glob {
        walk.entries
            .retain(|e| e["path"].as_str().is_some_and(|p| g.is_match(p)));
    }
    let mut listing = json!({ "entries": walk.entries, "truncated": walk.truncated });
    if walk.left.count > 0 {
        listing["notSearched"] = json!(walk.left);
    }
    Ok(listing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;

    fn set_mode(p: &Path, mode: u32) {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    /// Walks `dir` as a user that file modes bind, which root is not: `setfsuid` changes only
    /// the calling thread, and does nothing for a user that is not root.
    fn walked(dir: &Path) -> (Vec<String>, Value) {
        std::thread::scope(|s| {
            s.spawn(|| {
                // SAFETY: changes only this thread's file system user, and the thread ends here.
                unsafe { libc::setfsuid(65534) };
                let mut walk = Walk {
                    skip: PathBuf::new(),
                    hidden: true,
                    exclude: &[],
                    max_entries: DEFAULT_MAX_ENTRIES,
                    max_bytes: DEFAULT_MAX_BYTES,
                    deadline: None,
                    frames: None,
                    entries: Vec::new(),
                    bytes: 0,
                    truncated: false,
                    left: LeftOut::default(),
                };
                walk.walk(dir, "");
                assert!(!walk.truncated);
                let paths = walk.entries.iter().map(|e| e["path"].as_str().unwrap());
                (paths.map(str::to_owned).collect(), json!(walk.left))
            })
            .join()
            .unwrap()
        })
    }

    #[test]
    fn unreadable_folders_and_names_that_are_not_utf8_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        set_mode(dir.path(), 0o755);
        let shut = dir.path().join("shut");
        std::fs::create_dir(&shut).unwrap();
        std::fs::write(shut.join("in.txt"), "").unwrap();
        std::fs::write(dir.path().join(std::ffi::OsStr::from_bytes(b"bad\xff")), "").unwrap();
        std::fs::write(dir.path().join("ok.txt"), "").unwrap();
        set_mode(&shut, 0);
        let (entries, left) = walked(dir.path());
        set_mode(&shut, 0o755);
        assert_eq!(entries, ["ok.txt", "shut"]);
        assert_eq!(
            left,
            json!({"count": 2, "files": [
                {"path": "bad\u{FFFD}", "reason": "name"},
                {"path": "shut", "reason": "unreadable"},
            ]})
        );
    }

    #[test]
    fn a_recursive_list_skips_the_job_root() {
        let dir = tempfile::tempdir().unwrap();
        let broker = crate::broker::Broker::new(
            crate::policy::PolicyStore::open(&dir.path().join("policy.db")).unwrap(),
            crate::broker::capability::Defaults::default(),
            std::sync::Arc::new(crate::broker::SystemClock),
        );
        let vfs = Vfs::new(
            dir.path().join("vfs"),
            broker,
            crate::vfs::WatchBackend::Polling,
        );
        let ws = dir.path().join("vfs/workspace");
        std::fs::create_dir_all(ws.join(".jobs/1")).unwrap();
        std::fs::write(ws.join(".jobs/1/secret"), "").unwrap();
        std::fs::write(ws.join("a"), "").unwrap();
        let listed = list_files(&vfs, &json!({"path": "/workspace", "hidden": true})).unwrap();
        assert_eq!(listed["entries"], json!([{"path": "a", "kind": "file"}]));
    }

    #[test]
    fn what_is_left_out_is_counted_past_the_first_ten_names() {
        let dir = tempfile::tempdir().unwrap();
        set_mode(dir.path(), 0o755);
        for i in 0..12 {
            let name = [format!("bad{i:02}").as_bytes(), b"\xff"].concat();
            std::fs::write(dir.path().join(std::ffi::OsStr::from_bytes(&name)), "").unwrap();
        }
        let (entries, left) = walked(dir.path());
        assert!(entries.is_empty());
        assert_eq!(left["count"], 12);
        assert_eq!(left["files"].as_array().unwrap().len(), 10);
    }

    #[test]
    fn an_unreadable_listed_folder_is_reported_as_itself() {
        let dir = tempfile::tempdir().unwrap();
        set_mode(dir.path(), 0);
        let (entries, left) = walked(dir.path());
        set_mode(dir.path(), 0o755);
        assert!(entries.is_empty());
        assert_eq!(
            left,
            json!({"count": 1, "files": [{"path": ".", "reason": "unreadable"}]})
        );
    }
}
