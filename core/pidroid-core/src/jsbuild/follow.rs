//! Moves the source folder (`/files/repos/pidroid`) to the version of PiDroid just installed, when its current branch
//! holds nothing of the user's: the branch's tip is a commit PiDroid shipped, the index and the tracked files equal it,
//! nothing is where the new version adds a file, and no git operation is under way. Otherwise the folder stays as it is
//! and the user is owed an Inbox item saying why. Design:
//! `docs/superpowers/specs/2026-12-16-pidroid-v2-git-source-editing-design.md` section 4.
//!
//! The folder's `config` and `.gitattributes` are the agent's to write and a configured filter runs a command, so no
//! checkout, filter or hook runs here: blobs come from Rust's own store and are placed as raw bytes.
//!
//! A move stages everything it may place, both the new and the old content, in `<data>/js/follow.tmp` and syncs it,
//! records itself in `<data>/js/working-copy.json`, and then only renames and deletes in the folder. The branch ref
//! goes last. A step that fails, or a start that finds a move cut off, finishes it or puts the old content back, using
//! what was staged: that needs no free space. The record of a move goes once the move is over, by deleting it when it
//! cannot be rewritten, and a move is dropped without touching the folder once `HEAD` has left its branch or the branch
//! holds another commit: what is there then is the user's.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use gix::index::entry::{Flags, Mode, Stat};
use gix::object::tree::EntryKind;
use gix::objs::Kind;
use gix::ObjectId;
use serde::{Deserialize, Serialize};

use super::git::{self, GitError};
use super::repo;
use super::source::BaseManifest;
use crate::disk_space::DiskSpace;

#[cfg(test)]
mod tests;

/// The folder in `<data>/js` a move is staged in: on the same file system as the source folder.
const STAGE: &str = "follow.tmp";

/// The most paths an item names.
const MAX_LISTED: usize = 20;

/// The most commits walked from `HEAD` in search of the shipped commit.
const MAX_ANCESTRY: usize = 1000;

/// The entries of a commit's tree ([`git::tree_listing`]).
type Listing = BTreeMap<String, (ObjectId, EntryKind)>;

/// Why a folder that is behind was not moved.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Why {
    Commits,
    Uncommitted,
    /// Paths where something is in the way of a file the new version adds: at most [`MAX_LISTED`], and how many.
    InTheWay(Vec<String>, usize),
    Detached,
    Busy,
    /// A write failed. The move is tried again at each start.
    Failed,
}

impl Why {
    fn code(&self) -> &'static str {
        match self {
            Why::Commits => "commits",
            Why::Uncommitted => "uncommitted",
            Why::InTheWay(..) => "in_the_way",
            Why::Detached => "detached",
            Why::Busy => "busy",
            Why::Failed => "failed",
        }
    }
}

/// What to do with the folder.
#[derive(Debug, PartialEq, Eq)]
enum Plan {
    /// Up to date, or ahead.
    Current,
    Move(Moving),
    Behind(Why),
    /// Not a repository Rust may write to, or the new commit is not there yet.
    Skip,
}

/// A move of the branch `branch` (a full ref name) from one shipped commit to another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Moving {
    branch: String,
    from: String,
    to: String,
}

/// The Inbox item owed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Behind {
    base: String,
    why: String,
    files: Vec<String>,
    count: usize,
}

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Record {
    /// The shipped commit already dealt with: the folder is looked at once per version.
    done: Option<String>,
    /// The move under way.
    moving: Option<Moving>,
    behind: Option<Behind>,
    /// The shipped commit a failed write has already been reported for.
    failed: Option<String>,
}

/// Called before each write, so a test can make any one of them fail.
type Step<'a> = dyn FnMut(Op) -> io::Result<()> + 'a;

/// What a step is about to do: write new data, which needs free space, or only move and delete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Alloc,
    Change,
}

/// Moves the source folder to the shipped commit `repo_commit`, or records why not. Call it once the repositories are
/// seeded ([`repo::seed`]) and before anything else uses the folder. An error leaves the folder as it was (or, after
/// the branch moved, at the new version) and the next start tries again.
pub fn follow(
    root: &Path,
    vfs_files: &Path,
    repo_commit: &str,
    disk: &DiskSpace,
) -> io::Result<()> {
    follow_with(root, vfs_files, repo_commit, disk, &mut |_| Ok(()))
}

/// The detail of the Inbox item owed, if any (`crate::ui::inbox`): `result` (`behind`), `base`, `why`, `files` and
/// `count`. File it, then call [`clear_notice`].
pub fn owed_notice(root: &Path) -> Option<serde_json::Value> {
    let behind = read_record(root).behind?;
    Some(serde_json::json!({
        "result": "behind",
        "base": behind.base,
        "why": behind.why,
        "files": behind.files,
        "count": behind.count,
    }))
}

/// Forgets the item owed: it was filed, or another item tells the user the same.
pub fn clear_notice(root: &Path) {
    let mut record = read_record(root);
    if record.behind.take().is_some() {
        if let Err(e) = write_record(root, &record, &mut |_| Ok(())) {
            log::warn!(target: "pidroid::jsbuild", "recording that the source folder's item was filed: {e}");
        }
    }
}

/// Whether the source folder's `HEAD` is or descends from the commit PiDroid shipped, as the data directory `root`
/// records it: the folder is no longer behind.
pub fn caught_up(root: &Path, vfs_files: &Path) -> bool {
    let Some(shipped) = std::fs::read(root.join("js").join("base").join("manifest.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<BaseManifest>(&b).ok())
        .and_then(|m| parse(&m.repo_commit).ok())
    else {
        return false;
    };
    open_copy(&work_dir(vfs_files)).is_some_and(|repository| descends(&repository, shipped))
}

/// Whether the source folder's `HEAD` has the carried-over commits: it is or descends from the commit at
/// `refs/pidroid/rebased/<rebased>`. A missing ref means it does not.
pub fn is_current(vfs_files: &Path, rebased: &str) -> bool {
    let work = work_dir(vfs_files);
    let Some(repository) = open_copy(&work) else {
        return false;
    };
    repo::ref_value(&work.join(".git"), &["pidroid", "rebased"], rebased)
        .and_then(|tip| parse(&tip).ok())
        .is_some_and(|tip| descends(&repository, tip))
}

/// Whether `HEAD` is or descends from `to`.
fn descends(repository: &gix::Repository, to: ObjectId) -> bool {
    // Any failure to walk down to the shipped commit, a history over the limit included, means "not in it".
    repository.head_id().is_ok_and(|id| {
        let id = id.detach();
        id == to || git::is_ancestor(repository, to, id, MAX_ANCESTRY).unwrap_or(false)
    })
}

/// The record's path below the data directory. A restore of files sets it aside with what it replaces, so the restored
/// folder is looked at again.
pub(crate) const RECORD_PATH: &str = "js/working-copy.json";

fn record_path(root: &Path) -> PathBuf {
    root.join(RECORD_PATH)
}

/// The record; a missing or unreadable one is empty.
fn read_record(root: &Path) -> Record {
    let Ok(bytes) = fs::read(record_path(root)) else {
        return Record::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_else(|e| {
        log::warn!(target: "pidroid::jsbuild", "the source folder's record cannot be read and is dropped: {e}");
        let _ = fs::remove_file(record_path(root));
        Record::default()
    })
}

fn write_record(root: &Path, record: &Record, step: &mut Step) -> io::Result<()> {
    step(Op::Alloc)?;
    repo::write_atomic(&record_path(root), &serde_json::to_vec(record)?)
}

/// Records that no move is under way any more. When that cannot be written (a full disk), the whole record is deleted
/// instead: a journal left behind would be carried out again over whatever the folder holds by then.
fn close_journal(root: &Path, record: &mut Record, step: &mut Step) {
    record.moving = None;
    if let Err(e) = write_record(root, record, step) {
        log::warn!(target: "pidroid::jsbuild", "recording that the source folder's move is over: {e}");
        if let Err(e) = fs::remove_file(record_path(root)) {
            log::error!(target: "pidroid::jsbuild", "removing the source folder's record: {e}");
        }
    }
}

fn other(e: GitError) -> io::Error {
    match e {
        GitError::Io(e) => e,
        e => io::Error::new(io::ErrorKind::InvalidData, e.to_string()),
    }
}

fn parse(hex: &str) -> io::Result<ObjectId> {
    ObjectId::from_hex(hex.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "not a commit id"))
}

fn work_dir(vfs_files: &Path) -> PathBuf {
    vfs_files.join("repos").join("pidroid")
}

fn follow_with(
    root: &Path,
    vfs_files: &Path,
    repo_commit: &str,
    disk: &DiskSpace,
    step: &mut Step,
) -> io::Result<()> {
    let to = parse(repo_commit)?;
    let work = work_dir(vfs_files);
    let stage = root.join("js").join(STAGE);
    let mut record = read_record(root);
    if record.moving.is_none() {
        repo::remove_any(&stage)?;
    } else {
        if let Err(e) = recover(root, &work, &mut record, step) {
            note_failure(root, &mut record, repo_commit);
            return Err(e);
        }
        if record.moving.is_none() {
            let _ = repo::remove_any(&stage);
        }
    }
    if record.done.as_deref() == Some(repo_commit) {
        return Ok(());
    }
    match evaluate(root, &work, to)? {
        Plan::Skip => Ok(()),
        Plan::Current => {
            record.done = Some(repo_commit.into());
            record.behind = None;
            write_record(root, &record, step)
        }
        Plan::Behind(why) => {
            // A version that already had its item for a failed write gets no second one.
            let told = record.failed.as_deref() == Some(repo_commit) && record.behind.is_none();
            record.done = Some(repo_commit.into());
            record.behind = (!told).then(|| behind(repo_commit, &why));
            write_record(root, &record, step)
        }
        Plan::Move(moving) => {
            if disk.low(root) {
                log::warn!(target: "pidroid::jsbuild", "storage is low: the source folder is moved at a later start");
                return Ok(());
            }
            let moved = do_move(root, &work, &mut record, moving, step);
            if record.moving.is_none() {
                // What was staged is not needed again.
                let _ = repo::remove_any(&root.join("js").join(STAGE));
            }
            if let Err(e) = moved {
                if record.done.as_deref() != Some(repo_commit) {
                    note_failure(root, &mut record, repo_commit);
                }
                return Err(e);
            }
            Ok(())
        }
    }
}

fn behind(repo_commit: &str, why: &Why) -> Behind {
    let (files, count) = match why {
        Why::InTheWay(paths, count) => (paths.clone(), *count),
        _ => (Vec::new(), 0),
    };
    Behind {
        base: repo::rebased_name(repo_commit),
        why: why.code().into(),
        files,
        count,
    }
}

/// Records that a write failed for `repo_commit`: its item, once. `done` stays unset, so the next start tries again.
fn note_failure(root: &Path, record: &mut Record, repo_commit: &str) {
    if record.failed.as_deref() == Some(repo_commit) {
        return;
    }
    record.failed = Some(repo_commit.into());
    record.behind = Some(behind(repo_commit, &Why::Failed));
    if let Err(e) = write_record(root, record, &mut |_| Ok(())) {
        log::warn!(target: "pidroid::jsbuild", "recording that the source folder could not be moved: {e}");
    }
}

/// The user's repository, when it is one Rust may write to.
fn open_copy(work: &Path) -> Option<gix::Repository> {
    let dot_git = work.join(".git");
    let real = [
        work.to_path_buf(),
        dot_git.clone(),
        dot_git.join("objects"),
        dot_git.join("objects").join("pack"),
        dot_git.join("refs"),
    ]
    .iter()
    .all(|d| repo::is_real_dir(d));
    if !real || repo::exists(&dot_git.join("commondir")) {
        return None;
    }
    git::open_isolated(work).ok()
}

/// Whether `id` is a commit PiDroid shipped, whose tree the store has (the commit under a dirty build's is shipped
/// without its tree). "In a store pack" means "shipped" only because nothing but [`repo::seed`] writes packs there; the
/// user's commits reach the store as loose objects. The user's tags are not consulted.
fn shipped(root: &Path, store: &gix::Repository, id: ObjectId) -> io::Result<bool> {
    if !git::in_a_pack(&repo::store_dir(root), id).map_err(other)? {
        return Ok(false);
    }
    let commit = git::read_commit(store, id).map_err(other)?;
    Ok(store.has_object(commit.tree))
}

/// Whether a git operation is under way in the repository, or another program holds one of its locks.
fn busy(repository: &gix::Repository, work: &Path, branch: Option<&str>) -> bool {
    let dot_git = work.join(".git");
    let locks = ["index.lock", "HEAD.lock", "packed-refs.lock"]
        .into_iter()
        .map(str::to_string)
        .chain(branch.map(|b| format!("{b}.lock")));
    repository.state().is_some() || locks.into_iter().any(|l| repo::exists(&dot_git.join(l)))
}

/// The full name of the branch under `refs/heads/` that the `HEAD` file itself names.
fn head_branch(work: &Path) -> Option<String> {
    let head = work.join(".git").join("HEAD");
    fs::symlink_metadata(&head).ok().filter(|m| m.is_file())?;
    let text = fs::read_to_string(head).ok()?;
    let name = text.trim().strip_prefix("ref: ")?;
    let valid = <&gix::refs::FullNameRef>::try_from(name).is_ok();
    (valid && name.starts_with("refs/heads/")).then(|| name.to_string())
}

/// Looks at the folder, changing nothing.
fn evaluate(root: &Path, work: &Path, to: ObjectId) -> io::Result<Plan> {
    let Some(repository) = open_copy(work) else {
        return Ok(Plan::Skip);
    };
    let Ok(store) = git::open_isolated(&repo::store_dir(root)) else {
        return Ok(Plan::Skip);
    };
    if !store.has_object(to) || !repository.has_object(to) {
        return Ok(Plan::Skip);
    }
    // The branch `HEAD` is on, and its tip. Only a branch under `refs/heads/` whose ref holds a commit id itself can
    // be moved.
    let name = head_branch(work);
    let value = name.as_deref().and_then(|n| branch_value(work, n));
    let unborn = name.is_some() && value.is_none();
    let branch = name.zip(value.and_then(|v| ObjectId::from_hex(v.as_bytes()).ok()));
    if descends(&repository, to) {
        return Ok(Plan::Current);
    }
    if busy(&repository, work, branch.as_ref().map(|b| b.0.as_str())) {
        return Ok(Plan::Behind(Why::Busy));
    }
    let Some((branch, tip)) = branch else {
        return Ok(Plan::Behind(if unborn {
            Why::Commits
        } else {
            Why::Detached
        }));
    };
    if !shipped(root, &store, tip)? {
        return Ok(Plan::Behind(Why::Commits));
    }
    let old = git::tree_listing(&store, tip).map_err(other)?;
    let new = git::tree_listing(&store, to).map_err(other)?;
    if !index_matches(work, &old) || !work_tree_matches(work, &store, &old)? {
        return Ok(Plan::Behind(Why::Uncommitted));
    }
    let blocked = in_the_way(work, &old, &new)?;
    if !blocked.is_empty() {
        let count = blocked.len();
        let paths = blocked.into_iter().take(MAX_LISTED).collect();
        return Ok(Plan::Behind(Why::InTheWay(paths, count)));
    }
    Ok(Plan::Move(Moving {
        branch,
        from: tip.to_string(),
        to: to.to_string(),
    }))
}

fn read_index(path: &Path) -> Option<gix::index::File> {
    fs::symlink_metadata(path).ok().filter(|m| m.is_file())?;
    gix::index::File::at(path, gix::hash::Kind::Sha1, false, Default::default()).ok()
}

/// Whether the index holds exactly `tree`, with nothing staged, conflicted or set aside from the work tree.
///
/// An entry may say "regular file" where the tree has a symlink or an executable: the file system here has neither,
/// and isomorphic-git's `status` records a symlink so when it refreshes the index.
fn index_matches(work: &Path, tree: &Listing) -> bool {
    index_holds(&work.join(".git").join("index"), tree)
}

/// [`index_matches`] for the index at `path`.
fn index_holds(path: &Path, tree: &Listing) -> bool {
    let Some(index) = read_index(path) else {
        return false;
    };
    let set_aside =
        Flags::ASSUME_VALID | Flags::EXTENDED | Flags::INTENT_TO_ADD | Flags::SKIP_WORKTREE;
    let mut seen = BTreeSet::new();
    for entry in index.entries() {
        let Ok(path) = std::str::from_utf8(entry.path(&index)) else {
            return false;
        };
        let Some((id, kind)) = tree.get(path) else {
            return false;
        };
        let mode = match kind {
            EntryKind::Blob => entry.mode == Mode::FILE,
            EntryKind::BlobExecutable => {
                entry.mode == Mode::FILE || entry.mode == Mode::FILE_EXECUTABLE
            }
            EntryKind::Link => entry.mode == Mode::FILE || entry.mode == Mode::SYMLINK,
            EntryKind::Commit => entry.mode == Mode::COMMIT,
            EntryKind::Tree => false,
        };
        if entry.stage_raw() != 0
            || entry.flags.intersects(set_aside)
            || entry.id != *id
            || !mode
            || !seen.insert(path)
        {
            return false;
        }
    }
    seen.len() == tree.len()
}

/// The blob a path holds in `tree`: `None` for no entry, and for a submodule, which is left alone.
fn blob(tree: &Listing, path: &str) -> Option<ObjectId> {
    tree.get(path)
        .filter(|(_, kind)| *kind != EntryKind::Commit)
        .map(|(id, _)| *id)
}

/// The metadata at `work/path` if every directory on the way there is a real directory.
fn metadata(work: &Path, path: &str) -> io::Result<Option<fs::Metadata>> {
    let mut at = work.to_path_buf();
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        at.push(part);
        let found = match fs::symlink_metadata(&at) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        if parts.peek().is_none() {
            return Ok(Some(found));
        }
        if !found.is_dir() {
            return Ok(None);
        }
    }
    Ok(None)
}

/// Whether `work/path` holds what `id` says: a regular file with the blob's bytes, or for `None` no file (nothing, or a
/// directory).
fn holds(
    work: &Path,
    store: &gix::Repository,
    path: &str,
    id: Option<ObjectId>,
) -> io::Result<bool> {
    let found = metadata(work, path)?;
    let Some(id) = id else {
        return Ok(found.is_none_or(|m| m.is_dir()));
    };
    let Some(found) = found.filter(|m| m.is_file()) else {
        return Ok(false);
    };
    let size = store
        .find_header(id)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?
        .size();
    if found.len() != size {
        return Ok(false);
    }
    let bytes = fs::read(work.join(path))?;
    Ok(gix::objs::compute_hash(id.kind(), Kind::Blob, &bytes).is_ok_and(|have| have == id))
}

fn work_tree_matches(work: &Path, store: &gix::Repository, tree: &Listing) -> io::Result<bool> {
    for path in tree.keys() {
        if let Some(id) = blob(tree, path) {
            if !holds(work, store, path, Some(id))? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Whether the directory `path` holds nothing but files the move removes.
fn only_removed(work: &Path, path: &str, old: &Listing, new: &Listing) -> io::Result<bool> {
    let mut any = false;
    for entry in fs::read_dir(work.join(path))? {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            return Ok(false);
        };
        let child = format!("{path}/{name}");
        let removed = if entry.file_type()?.is_dir() {
            only_removed(work, &child, old, new)?
        } else {
            blob(old, &child).is_some() && !new.contains_key(&child)
        };
        if !removed {
            return Ok(false);
        }
        any = true;
    }
    Ok(any)
}

/// The paths where something stands where `new` adds a file: an untracked or ignored file or directory.
fn in_the_way(work: &Path, old: &Listing, new: &Listing) -> io::Result<BTreeSet<String>> {
    let mut blocked = BTreeSet::new();
    for path in new.keys() {
        if blob(new, path).is_none() || old.contains_key(path) {
            continue;
        }
        // Each parent, then the path itself.
        let ends = path.match_indices('/').map(|(i, _)| i).chain([path.len()]);
        for end in ends {
            let at = &path[..end];
            let found = match fs::symlink_metadata(work.join(at)) {
                Ok(m) => m,
                Err(e) if e.kind() == io::ErrorKind::NotFound => break,
                Err(e) => return Err(e),
            };
            let removed = blob(old, at).is_some() && !new.contains_key(at);
            if end < path.len() {
                if found.is_dir() {
                    continue;
                }
                if !removed {
                    blocked.insert(at.to_string());
                }
                // A file the move removes: nothing is below it.
            } else if !(found.is_dir() && only_removed(work, at, old, new)?) {
                blocked.insert(at.to_string());
            }
            break;
        }
    }
    Ok(blocked)
}

/// The directories `path` is in, shortest first.
fn parents(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').map(|(i, _)| &path[..i])
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Direction {
    Forward,
    Back,
}

/// What of a move has to be staged.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Need {
    /// Everything either direction may place: before a move begins.
    Both,
    /// What going one way from where the folder stands still places. What a cut-off move staged and has not used is
    /// reused, so this usually writes nothing.
    Only(Direction),
}

/// A move, and what it places, staged in [`STAGE`].
struct Staged<'a> {
    work: &'a Path,
    dir: PathBuf,
    store: gix::Repository,
    moving: Moving,
    old: Listing,
    new: Listing,
    /// The paths whose blob differs.
    changes: Vec<String>,
}

/// Whether the regular file at `path` is the blob `id`.
fn is_blob(path: &Path, id: ObjectId) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
        && fs::read(path).is_ok_and(|bytes| {
            gix::objs::compute_hash(id.kind(), Kind::Blob, &bytes).is_ok_and(|have| have == id)
        })
}

/// Writes a staged file; [`Staged::prepare`] syncs them together.
fn stage_file(path: &Path, bytes: &[u8], step: &mut Step) -> io::Result<()> {
    step(Op::Alloc)?;
    repo::create_new_file(path)?.write_all(bytes)
}

impl<'a> Staged<'a> {
    /// Reads what the move changes. Writes nothing.
    fn load(root: &Path, work: &'a Path, moving: &Moving) -> io::Result<Self> {
        let dir = root.join("js").join(STAGE);
        let store = git::open_isolated(&repo::store_dir(root)).map_err(other)?;
        let (from, to) = (parse(&moving.from)?, parse(&moving.to)?);
        let old = git::tree_listing(&store, from).map_err(other)?;
        let new = git::tree_listing(&store, to).map_err(other)?;
        let paths: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
        let changes: Vec<String> = paths
            .into_iter()
            .filter(|p| blob(&old, p) != blob(&new, p))
            .cloned()
            .collect();
        Ok(Staged {
            work,
            dir,
            store,
            moving: moving.clone(),
            old,
            new,
            changes,
        })
    }

    /// Stages what `need` names and is not there already, and syncs it.
    fn prepare(&self, need: Need, step: &mut Step) -> io::Result<()> {
        if !repo::ensure_real_dir(&self.dir)? {
            repo::remove_any(&self.dir)?;
            fs::create_dir(&self.dir)?;
        }
        let mut wrote = false;
        let sides = [
            (Direction::Forward, "new", &self.new),
            (Direction::Back, "old", &self.old),
        ];
        for (direction, side, tree) in sides {
            if need != Need::Both && need != Need::Only(direction) {
                continue;
            }
            for (i, path) in self.changes.iter().enumerate() {
                let Some(id) = blob(tree, path) else {
                    continue;
                };
                if need != Need::Both && holds(self.work, &self.store, path, Some(id))? {
                    continue;
                }
                let file = self.dir.join(format!("{side}-{i}"));
                if !is_blob(&file, id) {
                    let bytes = git::read_blob(&self.store, id).map_err(other)?;
                    stage_file(&file, &bytes, step)?;
                    wrote = true;
                }
            }
        }
        for (direction, side, tree) in sides {
            let placed = match need {
                Need::Both => true,
                Need::Only(d) if d != direction => false,
                // Where `place` replaces the index.
                Need::Only(Direction::Forward) => !index_matches(self.work, &self.new),
                Need::Only(Direction::Back) => index_matches(self.work, &self.new),
            };
            let to = self.dir.join(format!("index-{side}"));
            if placed && !index_holds(&to, tree) {
                self.stage_index(side, tree, step)?;
                wrote = true;
            }
        }
        if need != Need::Only(Direction::Back) {
            let (from, to) = (&self.moving.from, &self.moving.to);
            let tags = self.work.join(".git");
            let tagged = repo::ref_exists_in(&tags, &["tags"], &repo::base_tag(from));
            for (name, id, needed) in [("ref", to, true), ("tag", from, !tagged)] {
                let file = self.dir.join(name);
                let text = format!("{id}\n");
                if needed && fs::read(&file).ok().as_deref() != Some(text.as_bytes()) {
                    stage_file(&file, text.as_bytes(), step)?;
                    wrote = true;
                }
            }
        }
        if wrote {
            step(Op::Change)?;
            crate::export::sync_tree(&self.dir)?;
        }
        Ok(())
    }

    /// `index-new` or `index-old`. An entry whose content stays keeps the file's recorded `stat`; a changed one takes
    /// the staged file's, which a rename keeps. The old index is the user's own bytes while it still holds the old tree.
    fn stage_index(&self, side: &str, tree: &Listing, step: &mut Step) -> io::Result<()> {
        let live = self.work.join(".git").join("index");
        let to = self.dir.join(format!("index-{side}"));
        step(Op::Alloc)?;
        repo::remove_any(&to)?;
        if side == "old" && index_matches(self.work, &self.old) {
            fs::copy(&live, &to)?;
            return Ok(());
        }
        let current = read_index(&live);
        let stats: BTreeMap<Vec<u8>, (ObjectId, Stat)> = current
            .iter()
            .flat_map(|index| {
                index
                    .entries()
                    .iter()
                    .map(|e| (e.path(index).to_vec(), (e.id, e.stat)))
            })
            .collect();
        let commit = parse(if side == "old" {
            &self.moving.from
        } else {
            &self.moving.to
        })?;
        let tree_id = git::read_commit(&self.store, commit).map_err(other)?.tree;
        let mut index = self
            .store
            .index_from_tree(&tree_id)
            .map_err(|e| io::Error::other(e.to_string()))?;
        for (entry, path) in index.entries_mut_with_paths() {
            if let Some((id, stat)) = stats.get(&path.to_vec()) {
                if *id == entry.id {
                    entry.stat = *stat;
                    continue;
                }
            }
            let Some(path) = std::str::from_utf8(path)
                .ok()
                .filter(|p| tree.contains_key(*p))
            else {
                continue;
            };
            let Ok(i) = self.changes.binary_search_by(|c| c.as_str().cmp(path)) else {
                continue;
            };
            // A file already in the folder is no longer staged.
            let staged = self.dir.join(format!("{side}-{i}"));
            let file = if repo::exists(&staged) {
                staged
            } else {
                self.work.join(path)
            };
            let meta = gix::index::fs::Metadata::from_path_no_follow(&file)?;
            entry.stat = Stat::from_fs(&meta).map_err(io::Error::other)?;
        }
        index.set_path(&to);
        index
            .write(Default::default(), gix::fs::SharedPermissions::default())
            .map_err(|e| io::Error::other(e.to_string()))
    }

    /// Puts the changed paths, then the index, to one side. Only what holds the other side's content is replaced: a
    /// path already there is left, and so is anything that is neither (the user's).
    fn place(&self, direction: Direction, step: &mut Step) -> io::Result<()> {
        let (side, source, target) = match direction {
            Direction::Forward => ("new", &self.old, &self.new),
            Direction::Back => ("old", &self.new, &self.old),
        };
        let mut touched = BTreeSet::new();
        // Removals go first: a file may give way to a directory, or a directory to a file.
        for path in &self.changes {
            let Some(id) = blob(source, path) else {
                continue;
            };
            if blob(target, path).is_some() || !holds(self.work, &self.store, path, Some(id))? {
                continue;
            }
            step(Op::Change)?;
            let at = self.work.join(path);
            fs::remove_file(&at)?;
            let mut parent = at.parent();
            while let Some(dir) = parent.filter(|d| *d != self.work) {
                if fs::remove_dir(dir).is_err() {
                    break;
                }
                parent = dir.parent();
            }
            touched.extend(parent.map(Path::to_path_buf));
        }
        // A cut or a failure can leave a directory made for a file that never arrived.
        if direction == Direction::Back {
            let kept: BTreeSet<&str> = target.keys().flat_map(|p| parents(p)).collect();
            let made: BTreeSet<&str> = source.keys().flat_map(|p| parents(p)).collect();
            // Deepest first: a path sorts after its parent.
            for dir in made.difference(&kept).collect::<Vec<_>>().into_iter().rev() {
                if metadata(self.work, dir)?.is_some_and(|m| m.is_dir()) {
                    step(Op::Change)?;
                    if fs::remove_dir(self.work.join(dir)).is_ok() {
                        touched.extend(self.work.join(dir).parent().map(Path::to_path_buf));
                    }
                }
            }
        }
        'files: for (i, path) in self.changes.iter().enumerate() {
            let Some(id) = blob(target, path) else {
                continue;
            };
            if holds(self.work, &self.store, path, Some(id))? {
                continue;
            }
            let before = blob(source, path);
            let at = self.work.join(path);
            if !holds(self.work, &self.store, path, before)? {
                continue;
            }
            let mut dir = self.work.to_path_buf();
            let mut parts = path.split('/').collect::<Vec<_>>();
            parts.pop();
            for part in parts {
                dir.push(part);
                if !repo::exists(&dir) {
                    step(Op::Change)?;
                }
                if !repo::ensure_real_dir(&dir)? {
                    // Something of the user's is where a directory has to be: the file is not restored.
                    if direction == Direction::Back {
                        continue 'files;
                    }
                    return Err(io::Error::other(format!("{path}: not a directory")));
                }
                touched.extend(dir.parent().map(Path::to_path_buf));
            }
            if repo::is_real_dir(&at) {
                // An empty directory gives way; one with something of the user's stays, and the file is not restored.
                step(Op::Change)?;
                if let Err(e) = fs::remove_dir(&at) {
                    if direction == Direction::Back {
                        continue;
                    }
                    return Err(e);
                }
            }
            step(Op::Change)?;
            fs::rename(self.dir.join(format!("{side}-{i}")), &at)?;
            touched.extend(at.parent().map(Path::to_path_buf));
        }
        for dir in touched {
            if repo::is_real_dir(&dir) {
                crate::datadir::sync_dir(&dir)?;
            }
        }
        let dot_git = self.work.join(".git");
        let replace = match direction {
            Direction::Forward => !index_matches(self.work, &self.new),
            Direction::Back => index_matches(self.work, &self.new),
        };
        if replace {
            step(Op::Change)?;
            fs::rename(
                self.dir.join(format!("index-{side}")),
                dot_git.join("index"),
            )?;
            crate::datadir::sync_dir(&dot_git)?;
        }
        Ok(())
    }

    /// Adds the old version's base tag if it is missing.
    fn tag(&self, step: &mut Step) -> io::Result<()> {
        let dot_git = self.work.join(".git");
        let name = repo::base_tag(&self.moving.from);
        if repo::ref_exists_in(&dot_git, &["tags"], &name) {
            return Ok(());
        }
        let tags = dot_git.join("refs").join("tags");
        if !repo::ensure_real_dir(&tags)? {
            return Err(io::Error::other("refs/tags is not a directory"));
        }
        step(Op::Change)?;
        match repo::link_new(&self.dir.join("tag"), &tags.join(name)) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => Err(e),
            _ => crate::datadir::sync_dir(&tags),
        }
    }

    /// Moves the branch: the step that makes the move done.
    fn move_branch(&self, step: &mut Step) -> io::Result<()> {
        let dot_git = self.work.join(".git");
        let mut dir = dot_git.clone();
        let mut parts: Vec<&str> = self.moving.branch.split('/').collect();
        let name = parts.pop().unwrap_or_default();
        for part in parts {
            dir.push(part);
            if !repo::ensure_real_dir(&dir)? {
                return Err(io::Error::other("the branch's directory is not one"));
            }
        }
        if branch_value(self.work, &self.moving.branch).as_deref() != Some(&self.moving.from) {
            return Err(io::Error::other("the branch moved meanwhile"));
        }
        step(Op::Change)?;
        fs::rename(self.dir.join("ref"), dir.join(name))?;
        crate::datadir::sync_dir(&dir)
    }

    fn forward(&self, step: &mut Step) -> io::Result<()> {
        self.tag(step)?;
        self.place(Direction::Forward, step)?;
        self.move_branch(step)
    }

    /// Whether a cut-off move can be finished: nothing but its own steps happened since.
    fn can_continue(&self, repository: &gix::Repository) -> io::Result<bool> {
        let on_branch = head_branch(self.work).as_deref() == Some(&self.moving.branch);
        if !on_branch
            || branch_value(self.work, &self.moving.branch).as_deref() != Some(&self.moving.from)
            || busy(repository, self.work, Some(&self.moving.branch))
            || !(index_matches(self.work, &self.old) || index_matches(self.work, &self.new))
        {
            return Ok(false);
        }
        for path in &self.changes {
            let (old, new) = (blob(&self.old, path), blob(&self.new, path));
            // For a path one side lacks, "nothing there" holds it.
            if !holds(self.work, &self.store, path, old)?
                && !holds(self.work, &self.store, path, new)?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// The commit id the branch's ref holds, loose or packed.
fn branch_value(work: &Path, branch: &str) -> Option<String> {
    let mut parts: Vec<&str> = branch.strip_prefix("refs/")?.split('/').collect();
    let name = parts.pop()?;
    repo::ref_value(&work.join(".git"), &parts, name)
}

/// Stages the move, records it and carries it out. A step that fails puts the folder back.
fn do_move(
    root: &Path,
    work: &Path,
    record: &mut Record,
    moving: Moving,
    step: &mut Step,
) -> io::Result<()> {
    repo::remove_any(&root.join("js").join(STAGE))?;
    let staged = Staged::load(root, work, &moving)?;
    staged.prepare(Need::Both, step)?;
    record.moving = Some(moving.clone());
    if let Err(e) = write_record(root, record, step) {
        // Nothing in the folder has changed, and no journal may say otherwise: the write may have landed.
        record.moving = None;
        let _ = fs::remove_file(record_path(root));
        return Err(e);
    }
    if let Err(e) = staged.forward(step) {
        return Err(undo(root, &staged, record, step, e));
    }
    finish(root, record, step);
    Ok(())
}

/// After `error` in a move: rolls back unless the branch already moved. Returns the error. A rollback that fails leaves
/// the journal for the next start.
fn undo(
    root: &Path,
    staged: &Staged,
    record: &mut Record,
    step: &mut Step,
    error: io::Error,
) -> io::Error {
    let moved =
        branch_value(staged.work, &staged.moving.branch).as_deref() == Some(&staged.moving.to);
    if moved {
        // Only the sync after the rename failed.
        finish(root, record, step);
        return error;
    }
    match roll_back(staged, step) {
        Ok(()) => close_journal(root, record, step),
        Err(e) => {
            log::error!(target: "pidroid::jsbuild", "putting the source folder back: {e}")
        }
    }
    error
}

fn roll_back(staged: &Staged, step: &mut Step) -> io::Result<()> {
    staged.prepare(Need::Only(Direction::Back), step)?;
    staged.place(Direction::Back, step)
}

/// Records a finished move.
fn finish(root: &Path, record: &mut Record, step: &mut Step) {
    record.done = record.moving.take().map(|m| m.to);
    record.behind = None;
    record.failed = None;
    close_journal(root, record, step);
}

/// Fails if a file that says where `HEAD` and `branch` point is there but cannot be read, so that a passing error is
/// not taken for the branch having gone elsewhere.
fn refs_readable(work: &Path, branch: &str) -> io::Result<()> {
    let dot_git = work.join(".git");
    for name in ["HEAD", "packed-refs", branch] {
        match fs::read(dot_git.join(name)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

/// Finishes or rolls back the move a start found recorded, or drops it when the folder is no longer where the move left
/// it. An error, and a repository that cannot be opened, leave the journal for a later start.
fn recover(root: &Path, work: &Path, record: &mut Record, step: &mut Step) -> io::Result<()> {
    let Some(moving) = record.moving.clone() else {
        return Ok(());
    };
    if !moving.branch.starts_with("refs/heads/") {
        close_journal(root, record, step);
        return Ok(());
    }
    let Some(repository) = open_copy(work) else {
        return Ok(());
    };
    refs_readable(work, &moving.branch)?;
    let value = branch_value(work, &moving.branch);
    if value.as_deref() == Some(&moving.to) {
        finish(root, record, step);
        return Ok(());
    }
    let store = git::open_isolated(&repo::store_dir(root)).map_err(other)?;
    let mut known = head_branch(work).as_deref() == Some(&moving.branch)
        && value.as_deref() == Some(&moving.from);
    for hex in [&moving.from, &moving.to] {
        known = known && shipped(root, &store, parse(hex)?)?;
    }
    if !known {
        close_journal(root, record, step);
        return Ok(());
    }
    let staged = Staged::load(root, work, &moving)?;
    if !staged.can_continue(&repository)? {
        roll_back(&staged, step)?;
        close_journal(root, record, step);
        return Ok(());
    }
    let forward = staged
        .prepare(Need::Only(Direction::Forward), step)
        .and_then(|()| staged.forward(step));
    if let Err(e) = forward {
        return Err(undo(root, &staged, record, step, e));
    }
    finish(root, record, step);
    Ok(())
}
