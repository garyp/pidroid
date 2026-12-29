//! Rust's reading of git: the commits of PiDroid's JS source, read, replayed and checked out with gix
//! (gitoxide) and no `git` binary, network, credentials or hooks. The design is in
//! `docs/superpowers/specs/2026-12-16-pidroid-v2-git-source-editing-design.md` sections 2 and 4.
//!
//! A repository here is untrusted input (the agent writes it), so:
//!
//! - [`open_isolated`] opens only the repository's own `config` (no includes, no system or user configuration, no
//!   environment), refuses a `.git` that is a file or a symlink, and refuses object directories that are symlinks or
//!   name alternates. Objects come only from the repository's own `objects/` directory.
//! - Every object read here is hashed again and compared with the id it was asked for. gix does not verify an
//!   object's hash when it reads it, so a commit id from [`files_under`], [`import`] and the other readers names an
//!   exact snapshot.
//! - Walks and copies have size and count limits ([`ImportCaps`], the `max_commits` arguments).
//!
//! The cherry-pick is gix's [`gix::Repository::merge_trees`]
//! (`gix-0.91.0/src/repository/merge.rs`) with the commit's parent tree as the ancestor, the new base as ours and the
//! commit's tree as theirs, the three-way merge `git cherry-pick` performs; unresolved conflicts are judged by
//! `gix_merge::tree::TreatAsUnresolved::git()` (`gix-merge-0.24.0/src/tree/mod.rs`). No ref is moved.
//! The checkout is gix's worktree-state checkout, driven as `gix::clone::PrepareCheckout::main_worktree` does
//! (`gix-0.91.0/src/clone/checkout.rs`): an index built from the tree, `gix_worktree_state::checkout`, then the index
//! written.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use gix::bstr::ByteSlice;
use gix::object::tree::EntryKind;
use gix::objs::Kind;
use gix::prelude::Write as _;
use gix::ObjectId;

/// Why a git operation failed.
#[derive(Debug, thiserror::Error)]
pub enum GitError {
    /// A commit on a first-parent chain, or being replayed, has more than one parent.
    #[error("commit {0} is a merge commit")]
    MergeCommit(ObjectId),
    /// An object, a history or an import is over its limit.
    #[error("the repository is over a size limit")]
    TooLarge,
    /// An object, a commit or a path is not in the repository.
    #[error("not found in the repository")]
    NotFound,
    /// The repository is not one PiDroid reads (a symlink, a gitfile, alternates, a hash mismatch, ...).
    #[error("refused: {0}")]
    Refused(String),
    /// A file-system error.
    #[error("git i/o error: {0}")]
    Io(#[from] std::io::Error),
    /// gix itself failed (a corrupt object, an unreadable configuration, ...).
    #[error("git error: {0}")]
    Git(String),
}

fn git<E: std::fmt::Display>(error: E) -> GitError {
    GitError::Git(error.to_string())
}

/// One entry of a tree read by [`files_under`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// A regular, non-executable file.
    File { bytes: Vec<u8> },
    /// Anything else: `kind` is `"symlink"`, `"submodule"` or `"executable"`.
    Other { kind: &'static str },
}

/// What [`cherry_pick`] produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Picked {
    /// The new commit, written to the repository.
    Commit(ObjectId),
    /// The commit's change is already in the base: nothing to commit.
    Empty,
    /// The change does not apply; the paths (sorted) that conflict.
    Conflict { paths: Vec<String> },
}

/// The limits [`import`] enforces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportCaps {
    /// Commits copied.
    pub max_commits: usize,
    /// Bytes in one object.
    pub max_object: u64,
    /// Bytes in all the objects copied.
    pub max_total: u64,
}

impl ImportCaps {
    const DEFAULT_MAX_OBJECT: u64 = 16 << 20;
}

impl Default for ImportCaps {
    fn default() -> Self {
        ImportCaps {
            max_commits: 1000,
            max_object: Self::DEFAULT_MAX_OBJECT,
            max_total: 64 << 20,
        }
    }
}

/// Depth limit for tree recursion (git itself has none; real source trees are far shallower).
const MAX_TREE_DEPTH: usize = 64;

/// The most tree entries one walk ([`files_under`], [`changed_paths`], [`changed_files_outside`], and each side of
/// the merge [`cherry_pick`] makes) visits. A tree can
/// name one subtree many times, so a small repository can describe a huge tree; the walk stops with `TooLarge` past
/// this. PiDroid's whole repository has about 1,500 files (1,451 at the time of writing) and `runtime-js/src` about
/// 130.
pub const MAX_WALK_ENTRIES: usize = 20_000;

/// The most bytes (trees and blobs) one walk reads, for the same reason as [`MAX_WALK_ENTRIES`]. PiDroid's whole
/// repository is about 22 MB of blobs and `runtime-js/src` about 1 MB.
const MAX_WALK_BYTES: u64 = 64 << 20;

/// What one walk has visited and read so far, against [`MAX_WALK_ENTRIES`] and [`MAX_WALK_BYTES`].
#[derive(Default)]
struct Walk {
    entries: usize,
    bytes: u64,
}

impl Walk {
    fn count(&mut self, entries: usize, bytes: usize) -> Result<(), GitError> {
        self.entries = self.entries.saturating_add(entries);
        self.bytes = self.bytes.saturating_add(bytes as u64);
        if self.entries > MAX_WALK_ENTRIES || self.bytes > MAX_WALK_BYTES {
            return Err(GitError::TooLarge);
        }
        Ok(())
    }

    fn tree(&mut self, repo: &gix::Repository, id: ObjectId) -> Result<gix::objs::Tree, GitError> {
        let data = read_kind(repo, id, Kind::Tree)?;
        let tree = gix::objs::TreeRef::from_bytes(&data, repo.object_hash()).map_err(git)?;
        self.count(tree.entries.len(), data.len())?;
        Ok(tree.into_owned())
    }

    fn blob(&mut self, repo: &gix::Repository, id: ObjectId) -> Result<Vec<u8>, GitError> {
        let data = read_kind(repo, id, Kind::Blob)?;
        self.count(0, data.len())?;
        Ok(data)
    }
}

fn real_dir(path: &Path, what: &str) -> Result<(), GitError> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Err(GitError::Refused(format!("{what} is a symlink")));
    }
    if !meta.is_dir() {
        return Err(GitError::Refused(format!("{what} is not a directory")));
    }
    Ok(())
}

/// Opens the repository at `git_dir` (a git directory, or a working tree whose `.git` is a real directory) with
/// nothing read but the repository's own `config`.
pub fn open_isolated(git_dir: &Path) -> Result<gix::Repository, GitError> {
    let top = std::fs::symlink_metadata(git_dir)?;
    if top.file_type().is_symlink() {
        return Err(GitError::Refused("the repository path is a symlink".into()));
    }
    let dot_git = git_dir.join(".git");
    let dir: PathBuf = match std::fs::symlink_metadata(&dot_git) {
        Ok(_) => {
            real_dir(&dot_git, ".git")?;
            dot_git
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => git_dir.to_path_buf(),
        Err(e) => return Err(e.into()),
    };
    real_dir(&dir, "the git directory")?;
    let objects = dir.join("objects");
    real_dir(&objects, "objects")?;
    real_dir(&objects.join("pack"), "objects/pack")?;
    if std::fs::symlink_metadata(objects.join("info").join("alternates")).is_ok() {
        return Err(GitError::Refused("the repository uses alternates".into()));
    }
    // gix takes configuration and objects from the directory `commondir` names.
    if std::fs::symlink_metadata(dir.join("commondir")).is_ok() {
        return Err(GitError::Refused(
            "the repository has a commondir file".into(),
        ));
    }
    let options = gix::open::Options::isolated().open_path_as_is(true);
    gix::open_opts(dir, options).map_err(git)
}

/// The size limit for one object read outside [`import`] (which has its own in [`ImportCaps`]).
const MAX_OBJECT: u64 = ImportCaps::DEFAULT_MAX_OBJECT;

/// Reads an object of at most `max` bytes (its header is checked before the content is read) and checks that its
/// content hashes to `id`.
fn read_verified(
    repo: &gix::Repository,
    id: ObjectId,
    max: u64,
) -> Result<(Kind, Vec<u8>), GitError> {
    match repo.find_header(id) {
        Ok(header) if header.size() > max => return Err(GitError::TooLarge),
        Ok(_) => {}
        Err(_) => return Err(GitError::NotFound),
    }
    let object = repo
        .try_find_object(id)
        .map_err(git)?
        .ok_or(GitError::NotFound)?;
    let hash =
        gix::objs::compute_hash(repo.object_hash(), object.kind, &object.data).map_err(git)?;
    if hash != id {
        return Err(GitError::Refused(format!(
            "object {id} does not match its hash"
        )));
    }
    Ok((object.kind, object.detach().data))
}

fn read_kind(repo: &gix::Repository, id: ObjectId, want: Kind) -> Result<Vec<u8>, GitError> {
    let (kind, data) = read_verified(repo, id, MAX_OBJECT)?;
    if kind != want {
        return Err(GitError::Refused(format!(
            "object {id} is a {kind}, not a {want}"
        )));
    }
    Ok(data)
}

pub(crate) fn read_commit(
    repo: &gix::Repository,
    id: ObjectId,
) -> Result<gix::objs::Commit, GitError> {
    let data = read_kind(repo, id, Kind::Commit)?;
    let commit = gix::objs::CommitRef::from_bytes(&data, repo.object_hash()).map_err(git)?;
    commit.into_owned().map_err(git)
}

fn read_tree(repo: &gix::Repository, id: ObjectId) -> Result<gix::objs::Tree, GitError> {
    let data = read_kind(repo, id, Kind::Tree)?;
    let tree = gix::objs::TreeRef::from_bytes(&data, repo.object_hash()).map_err(git)?;
    Ok(tree.into_owned())
}

/// The regular files below `prefix` (a `/`-separated directory path, empty for the root) in `commit`'s tree, keyed by
/// their path relative to `prefix`. A missing `prefix` gives an empty map. `TooLarge` past [`MAX_WALK_ENTRIES`] entries
/// or [`MAX_WALK_BYTES`] bytes below `prefix`.
pub fn files_under(
    repo: &gix::Repository,
    commit: ObjectId,
    prefix: &str,
) -> Result<BTreeMap<String, Entry>, GitError> {
    let mut tree_id = read_commit(repo, commit)?.tree;
    for part in prefix.split('/').filter(|p| !p.is_empty()) {
        let tree = read_tree(repo, tree_id)?;
        match tree
            .entries
            .iter()
            .find(|e| e.filename.as_bstr() == part.as_bytes().as_bstr())
        {
            Some(e) if e.mode.is_tree() => tree_id = e.oid,
            _ => return Ok(BTreeMap::new()),
        }
    }
    let mut out = BTreeMap::new();
    collect_files(repo, tree_id, "", 0, &mut Walk::default(), &mut out)?;
    Ok(out)
}

fn collect_files(
    repo: &gix::Repository,
    tree_id: ObjectId,
    dir: &str,
    depth: usize,
    walk: &mut Walk,
    out: &mut BTreeMap<String, Entry>,
) -> Result<(), GitError> {
    if depth > MAX_TREE_DEPTH {
        return Err(GitError::TooLarge);
    }
    for entry in walk.tree(repo, tree_id)?.entries {
        check_component(entry.filename.as_ref())?;
        let name = entry
            .filename
            .to_str()
            .map_err(|_| GitError::Refused("a path is not UTF-8".into()))?;
        let path = if dir.is_empty() {
            name.to_string()
        } else {
            format!("{dir}/{name}")
        };
        match entry.mode.kind() {
            EntryKind::Tree => collect_files(repo, entry.oid, &path, depth + 1, walk, out)?,
            EntryKind::Blob => {
                let bytes = walk.blob(repo, entry.oid)?;
                out.insert(path, Entry::File { bytes });
            }
            EntryKind::BlobExecutable => {
                out.insert(path, Entry::Other { kind: "executable" });
            }
            EntryKind::Link => {
                out.insert(path, Entry::Other { kind: "symlink" });
            }
            EntryKind::Commit => {
                out.insert(path, Entry::Other { kind: "submodule" });
            }
        }
    }
    Ok(())
}

/// The first component of `path` (a `/`-separated directory path) in `commit`'s tree that exists and is not a
/// directory, as its path so far and its kind (`"symlink"`, `"submodule"`, `"executable"` or `"file"`). `None` when
/// every component is a directory or missing.
pub fn non_tree_on_path(
    repo: &gix::Repository,
    commit: ObjectId,
    path: &str,
) -> Result<Option<(String, &'static str)>, GitError> {
    let mut tree_id = read_commit(repo, commit)?.tree;
    let mut so_far = String::new();
    for part in path.split('/').filter(|p| !p.is_empty()) {
        if !so_far.is_empty() {
            so_far.push('/');
        }
        so_far.push_str(part);
        let tree = read_tree(repo, tree_id)?;
        let Some(e) = tree
            .entries
            .iter()
            .find(|e| e.filename.as_bstr() == part.as_bytes().as_bstr())
        else {
            return Ok(None);
        };
        match e.mode.kind() {
            EntryKind::Tree => tree_id = e.oid,
            EntryKind::Blob => return Ok(Some((so_far, "file"))),
            EntryKind::BlobExecutable => return Ok(Some((so_far, "executable"))),
            EntryKind::Link => return Ok(Some((so_far, "symlink"))),
            EntryKind::Commit => return Ok(Some((so_far, "submodule"))),
        }
    }
    Ok(None)
}

/// The entry at `path` (`/`-separated, from the root) in `commit`'s tree that is not itself a tree: the object and
/// the kind of entry. `None` when there is none.
pub fn entry_at(
    repo: &gix::Repository,
    commit: ObjectId,
    path: &str,
) -> Result<Option<(ObjectId, EntryKind)>, GitError> {
    let mut tree_id = read_commit(repo, commit)?.tree;
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        let tree = read_tree(repo, tree_id)?;
        let Some(e) = tree
            .entries
            .iter()
            .find(|e| e.filename.as_bstr() == part.as_bytes().as_bstr())
        else {
            return Ok(None);
        };
        match (parts.peek(), e.mode.is_tree()) {
            (Some(_), true) => tree_id = e.oid,
            (None, false) => return Ok(Some((e.oid, e.mode.kind()))),
            _ => return Ok(None),
        }
    }
    Ok(None)
}

/// Every entry of `commit`'s tree that is not itself a tree, by its path: the object and the kind of entry. No blob is
/// read. A tree with an unsafe path component or a path that is not UTF-8 is refused, and one over the walk caps is
/// `TooLarge`.
pub fn tree_listing(
    repo: &gix::Repository,
    commit: ObjectId,
) -> Result<BTreeMap<String, (ObjectId, EntryKind)>, GitError> {
    let tree = read_commit(repo, commit)?.tree;
    check_tree_names(repo, tree, 0)?;
    let mut out = BTreeMap::new();
    list_tree(repo, tree, "", 0, &mut Walk::default(), &mut out)?;
    Ok(out)
}

fn list_tree(
    repo: &gix::Repository,
    tree: ObjectId,
    dir: &str,
    depth: usize,
    walk: &mut Walk,
    out: &mut BTreeMap<String, (ObjectId, EntryKind)>,
) -> Result<(), GitError> {
    if depth > MAX_TREE_DEPTH {
        return Err(GitError::TooLarge);
    }
    for entry in walk.tree(repo, tree)?.entries {
        let name = entry
            .filename
            .to_str()
            .map_err(|_| GitError::Refused("a path is not UTF-8".into()))?;
        let path = if dir.is_empty() {
            name.to_string()
        } else {
            format!("{dir}/{name}")
        };
        if entry.mode.is_tree() {
            list_tree(repo, entry.oid, &path, depth + 1, walk, out)?;
        } else {
            out.insert(path, (entry.oid, entry.mode.kind()));
        }
    }
    Ok(())
}

/// The content of the blob `id`, checked against its hash.
pub(crate) fn read_blob(repo: &gix::Repository, id: ObjectId) -> Result<Vec<u8>, GitError> {
    read_kind(repo, id, Kind::Blob)
}

/// Whether `id` is in one of the pack indexes of the git directory `git_dir`. A loose object does not count.
pub(crate) fn in_a_pack(git_dir: &Path, id: ObjectId) -> Result<bool, GitError> {
    for entry in std::fs::read_dir(git_dir.join("objects").join("pack"))? {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == "idx")
            && gix::odb::pack::index::File::at(&path, id.kind())
                .map_err(git)?
                .lookup(id)
                .is_some()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// How many files differ between the trees of commits `a` and `b` outside the directory `skip` (a `/`-separated path):
/// a file that is added, removed, changed or whose mode changed counts once, and every file of a directory that only
/// one side has counts. Compares entry ids and descends only into directories whose ids differ, so no blob is read.
/// `TooLarge` past [`MAX_WALK_ENTRIES`] tree entries or [`MAX_WALK_BYTES`] bytes of trees.
pub fn changed_files_outside(
    repo: &gix::Repository,
    a: ObjectId,
    b: ObjectId,
    skip: &str,
) -> Result<usize, GitError> {
    Ok(changed_paths_outside(repo, a, b, skip)?.len())
}

/// The paths (sorted, `/`-separated, from the repository's root) of the files that differ between the trees of
/// commits `a` and `b`, counted as [`changed_files_outside`] counts them.
pub fn changed_paths(
    repo: &gix::Repository,
    a: ObjectId,
    b: ObjectId,
) -> Result<Vec<String>, GitError> {
    changed_paths_outside(repo, a, b, "")
}

fn changed_paths_outside(
    repo: &gix::Repository,
    a: ObjectId,
    b: ObjectId,
    skip: &str,
) -> Result<Vec<String>, GitError> {
    let (ta, tb) = (read_commit(repo, a)?.tree, read_commit(repo, b)?.tree);
    let skip: Vec<&str> = skip.split('/').filter(|p| !p.is_empty()).collect();
    let mut paths = Vec::new();
    let mut walk = Walk::default();
    diff_trees(
        repo,
        Some(ta),
        Some(tb),
        &skip,
        "",
        0,
        &mut walk,
        &mut paths,
    )?;
    paths.sort();
    Ok(paths)
}

/// `TooLarge` when the trees `a` and `b` differ by more than one capped walk ([`MAX_WALK_ENTRIES`] tree entries or
/// [`MAX_WALK_BYTES`] bytes of trees) can compare. Descends only into directories whose ids differ, as gix's tree
/// diff does.
fn within_walk_caps(repo: &gix::Repository, a: ObjectId, b: ObjectId) -> Result<(), GitError> {
    let mut walk = Walk::default();
    diff_trees(
        repo,
        Some(a),
        Some(b),
        &[],
        "",
        0,
        &mut walk,
        &mut Vec::new(),
    )
}

fn tree_entries(
    repo: &gix::Repository,
    id: Option<ObjectId>,
    walk: &mut Walk,
) -> Result<BTreeMap<Vec<u8>, (EntryKind, ObjectId)>, GitError> {
    let Some(id) = id else {
        return Ok(BTreeMap::new());
    };
    Ok(walk
        .tree(repo, id)?
        .entries
        .into_iter()
        .map(|e| (e.filename.to_vec(), (e.mode.kind(), e.oid)))
        .collect())
}

#[allow(clippy::too_many_arguments)]
fn diff_trees(
    repo: &gix::Repository,
    a: Option<ObjectId>,
    b: Option<ObjectId>,
    skip: &[&str],
    dir: &str,
    depth: usize,
    walk: &mut Walk,
    out: &mut Vec<String>,
) -> Result<(), GitError> {
    if depth > MAX_TREE_DEPTH {
        return Err(GitError::TooLarge);
    }
    let (ea, eb) = (tree_entries(repo, a, walk)?, tree_entries(repo, b, walk)?);
    let names: std::collections::BTreeSet<&Vec<u8>> = ea.keys().chain(eb.keys()).collect();
    for name in names {
        let (x, y) = (ea.get(name), eb.get(name));
        if x == y {
            continue;
        }
        let skipped = skip
            .first()
            .is_some_and(|s| s.as_bytes() == name.as_slice());
        let tree_of = |e: Option<&(EntryKind, ObjectId)>| {
            e.and_then(|(k, id)| (*k == EntryKind::Tree).then_some(*id))
        };
        let (da, db) = (tree_of(x), tree_of(y));
        if skipped && skip.len() == 1 {
            continue;
        }
        let path = if dir.is_empty() {
            name.to_str_lossy().into_owned()
        } else {
            format!("{dir}/{}", name.to_str_lossy())
        };
        if skipped && (da.is_some() || db.is_some()) {
            diff_trees(repo, da, db, &skip[1..], &path, depth + 1, walk, out)?;
            continue;
        }
        if da.is_some() || db.is_some() {
            // A directory on at least one side: the other side's file (if it is not a directory) counts too.
            diff_trees(repo, da, db, &[], &path, depth + 1, walk, out)?;
            if (x.is_some() && da.is_none()) || (y.is_some() && db.is_none()) {
                out.push(path);
            }
        } else {
            out.push(path);
        }
    }
    Ok(())
}

/// A parent that is not in the repository ends the walk there (a shallow boundary).
fn parents_of(repo: &gix::Repository, id: ObjectId) -> Result<Vec<ObjectId>, GitError> {
    match read_commit(repo, id) {
        Ok(c) => Ok(c.parents.to_vec()),
        Err(GitError::NotFound) => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// Whether `ancestor` is `tip` or reachable from it through parents, visiting at most `max_commits` commits
/// (`TooLarge` beyond that). A commit missing from a shallow repository ends its branch of the walk.
pub fn is_ancestor(
    repo: &gix::Repository,
    ancestor: ObjectId,
    tip: ObjectId,
    max_commits: usize,
) -> Result<bool, GitError> {
    let mut seen = HashSet::new();
    let mut queue = vec![tip];
    while let Some(id) = queue.pop() {
        if id == ancestor {
            return Ok(true);
        }
        if !seen.insert(id) {
            continue;
        }
        if seen.len() > max_commits {
            return Err(GitError::TooLarge);
        }
        queue.extend(parents_of(repo, id)?);
    }
    Ok(false)
}

/// The commits after `from_excl` up to `tip` along first parents, oldest first. `MergeCommit` when one of them has
/// more than one parent, `NotFound` when the chain ends (a root, or a shallow boundary) before `from_excl`, and
/// `TooLarge` beyond `max` commits.
pub fn first_parent_chain(
    repo: &gix::Repository,
    from_excl: ObjectId,
    tip: ObjectId,
    max: usize,
) -> Result<Vec<ObjectId>, GitError> {
    let mut chain = Vec::new();
    let mut at = tip;
    while at != from_excl {
        if chain.len() >= max {
            return Err(GitError::TooLarge);
        }
        let commit = read_commit(repo, at)?;
        if commit.parents.len() > 1 {
            return Err(GitError::MergeCommit(at));
        }
        chain.push(at);
        at = *commit.parents.first().ok_or(GitError::NotFound)?;
    }
    chain.reverse();
    Ok(chain)
}

/// The committer (name, email) of the commits [`cherry_pick`] writes.
pub const REPLAY_COMMITTER: (&str, &str) = ("PiDroid", "build@pidroid.invalid");

/// Applies `commit`'s change onto `onto` (a three-way merge of the commit's parent tree, `onto`'s tree and the
/// commit's tree) and writes the result as a commit with the original author, message and committer time and the
/// committer [`REPLAY_COMMITTER`], so picking the same commit onto the same base always writes the same commit.
/// Moves no ref. A merge commit is refused; a root commit applies against the empty tree.
pub fn cherry_pick(
    repo: &gix::Repository,
    commit: ObjectId,
    onto: ObjectId,
) -> Result<Picked, GitError> {
    let picked = read_commit(repo, commit)?;
    if picked.parents.len() > 1 {
        return Err(GitError::MergeCommit(commit));
    }
    let base_tree = match picked.parents.first() {
        Some(parent) => read_commit(repo, *parent)?.tree,
        None => ObjectId::empty_tree(repo.object_hash()),
    };
    let onto_commit = read_commit(repo, onto)?;
    // gix's merge diffs the base against each side with no limit and keeps every change in memory, so a commit that
    // adds a tree naming one subtree many times would exhaust memory. Walking each side with the caps first stops it.
    within_walk_caps(repo, base_tree, onto_commit.tree)?;
    within_walk_caps(repo, base_tree, picked.tree)?;
    let repo = &without_commands(repo)?;
    let options = repo.tree_merge_options().map_err(git)?;
    let mut outcome = repo
        .merge_trees(
            base_tree,
            onto_commit.tree,
            picked.tree,
            Default::default(),
            options,
        )
        .map_err(git)?;
    let how = gix::merge::tree::TreatAsUnresolved::git();
    if outcome.has_unresolved_conflicts(how) {
        let mut paths: Vec<String> = outcome
            .conflicts
            .iter()
            .filter(|c| c.is_unresolved(how))
            .map(|c| c.ours.location().to_str_lossy().into_owned())
            .collect();
        paths.sort();
        paths.dedup();
        return Ok(Picked::Conflict { paths });
    }
    let tree = outcome.tree.write().map_err(git)?.detach();
    if tree == onto_commit.tree {
        return Ok(Picked::Empty);
    }
    // The original committer time keeps the result a function of its inputs: a replay that is cut off and run again
    // writes the same commits.
    let committer = gix::actor::Signature {
        name: REPLAY_COMMITTER.0.into(),
        email: REPLAY_COMMITTER.1.into(),
        time: picked.committer.time,
    };
    let new = gix::objs::Commit {
        tree,
        parents: [onto].into(),
        author: picked.author,
        committer,
        encoding: picked.encoding,
        message: picked.message,
        extra_headers: Vec::new(),
    };
    Ok(Picked::Commit(
        repo.write_object(&new).map_err(git)?.detach(),
    ))
}

/// A copy of `repo` whose configuration has no `merge`, `filter` or `diff` section and no `core.attributesFile`, so a
/// merge in it runs only gix's built-in drivers. gix builds a merge's drivers from the repository's configuration
/// (`Repository::merge_resource_cache`, `gix-0.91.0/src/repository/merge.rs`: `merge.default` and
/// `merge.<name>.driver`) and runs a configured driver as a shell command (`gix-merge-0.24.0/src/blob/platform/merge.rs`).
/// The store's configuration is Rust's own ([`super::repo`] rewrites it at every start), but a merge never depends on
/// that: an attribute naming a driver that is not configured falls back to a built-in one.
fn without_commands(repo: &gix::Repository) -> Result<gix::Repository, GitError> {
    let mut repo = repo.clone();
    let mut config = repo.config_snapshot_mut();
    for name in ["merge", "filter", "diff"] {
        let ids: Vec<_> = config
            .sections_and_ids_by_name(name)
            .into_iter()
            .flatten()
            .map(|(_, id)| id)
            .collect();
        for id in ids {
            config.remove_section_by_id(id);
        }
    }
    let cores: Vec<_> = config
        .sections_and_ids_by_name("core")
        .into_iter()
        .flatten()
        .map(|(_, id)| id)
        .collect();
    for id in cores {
        if let Some(mut core) = config.section_mut_by_id(id) {
            while core.remove("attributesFile").is_some() {}
        }
    }
    config.commit().map_err(git)?;
    Ok(repo)
}

struct Copier<'a> {
    from: &'a gix::Repository,
    into: &'a gix::Repository,
    caps: ImportCaps,
    /// Bytes read from `from` so far, for every kind of object.
    total: u64,
}

impl Copier<'_> {
    /// Reads one object from `from` within the caps and counts its bytes.
    fn fetch(&mut self, id: ObjectId) -> Result<(Kind, Vec<u8>), GitError> {
        let (kind, data) = read_verified(self.from, id, self.caps.max_object)?;
        self.total = self.total.saturating_add(data.len() as u64);
        if self.total > self.caps.max_total {
            return Err(GitError::TooLarge);
        }
        Ok((kind, data))
    }

    fn store(&self, id: ObjectId, kind: Kind, data: &[u8]) -> Result<(), GitError> {
        let written = self.into.write_buf(kind, data).map_err(git)?;
        if written != id {
            return Err(GitError::Refused(format!(
                "object {id} was written as {written}"
            )));
        }
        Ok(())
    }

    /// Copies one object unless `into` has it.
    fn copy(&mut self, id: ObjectId) -> Result<(), GitError> {
        if self.into.has_object(id) {
            return Ok(());
        }
        let (kind, data) = self.fetch(id)?;
        self.store(id, kind, &data)
    }

    /// A tree's children first, then the tree, so a tree in `into` always has everything below it.
    fn copy_tree(&mut self, id: ObjectId, depth: usize) -> Result<(), GitError> {
        if depth > MAX_TREE_DEPTH {
            return Err(GitError::TooLarge);
        }
        if self.into.has_object(id) {
            return Ok(());
        }
        let (kind, data) = self.fetch(id)?;
        if kind != Kind::Tree {
            return Err(GitError::Refused(format!("object {id} is not a tree")));
        }
        let tree = gix::objs::TreeRef::from_bytes(&data, self.from.object_hash()).map_err(git)?;
        for entry in &tree.entries {
            match entry.mode.kind() {
                EntryKind::Tree => self.copy_tree(entry.oid.to_owned(), depth + 1)?,
                EntryKind::Commit => {}
                _ => self.copy(entry.oid.to_owned())?,
            }
        }
        self.store(id, kind, &data)
    }
}

/// Copies the objects of the commits reachable from `tip` and not from `stop` (whose own objects `into` already
/// has) into `into`, each checked against its hash and the `caps` (every byte read counts toward `max_total`).
/// Returns the commits, parents before children.
/// Parents are written before a commit and its tree before it, so a commit in `into` is always complete.
pub fn import(
    from: &gix::Repository,
    into: &gix::Repository,
    tip: ObjectId,
    stop: ObjectId,
    caps: ImportCaps,
) -> Result<Vec<ObjectId>, GitError> {
    let mut copier = Copier {
        from,
        into,
        caps,
        total: 0,
    };
    // Post-order walk: a commit is listed after all its parents.
    let mut order: Vec<ObjectId> = Vec::new();
    let mut raw: std::collections::HashMap<ObjectId, (Vec<u8>, ObjectId)> = Default::default();
    let mut seen: HashSet<ObjectId> = HashSet::new();
    let mut stack: Vec<(ObjectId, bool)> = vec![(tip, false)];
    while let Some((id, expanded)) = stack.pop() {
        if expanded {
            order.push(id);
            continue;
        }
        if id == stop || !seen.insert(id) {
            continue;
        }
        if seen.len() > caps.max_commits {
            return Err(GitError::TooLarge);
        }
        let (kind, data) = copier.fetch(id)?;
        if kind != Kind::Commit {
            return Err(GitError::Refused(format!("object {id} is not a commit")));
        }
        let (tree, parents): (ObjectId, Vec<ObjectId>) = {
            let commit =
                gix::objs::CommitRef::from_bytes(&data, from.object_hash()).map_err(git)?;
            (commit.tree(), commit.parents().collect())
        };
        stack.push((id, true));
        for parent in parents.into_iter().rev() {
            stack.push((parent, false));
        }
        raw.insert(id, (data, tree));
    }
    for id in &order {
        let (data, tree) = &raw[id];
        copier.copy_tree(*tree, 0)?;
        if !into.has_object(*id) {
            copier.store(*id, Kind::Commit, data)?;
        }
    }
    Ok(order)
}

/// The objects of `commits` (each with its tree, the trees below it and their blobs) that `has` says are missing,
/// read from `from` (each checked against its hash and `caps`), in an order that can be written one by one with every
/// object written after everything it names: a tree after its entries, a commit after its tree, and `commits` in the
/// order given (parents first). Submodule entries are skipped.
pub fn missing_objects(
    from: &gix::Repository,
    has: &dyn Fn(ObjectId) -> bool,
    commits: &[ObjectId],
    caps: ImportCaps,
) -> Result<Vec<(ObjectId, Kind, Vec<u8>)>, GitError> {
    if commits.len() > caps.max_commits {
        return Err(GitError::TooLarge);
    }
    let mut total: u64 = 0;
    let mut fetch = |id: ObjectId| -> Result<(Kind, Vec<u8>), GitError> {
        let (kind, data) = read_verified(from, id, caps.max_object)?;
        total = total.saturating_add(data.len() as u64);
        if total > caps.max_total {
            return Err(GitError::TooLarge);
        }
        Ok((kind, data))
    };
    let mut seen: HashSet<ObjectId> = HashSet::new();
    let mut out = Vec::new();
    for &commit in commits {
        if has(commit) || !seen.insert(commit) {
            continue;
        }
        let (kind, data) = fetch(commit)?;
        if kind != Kind::Commit {
            return Err(GitError::Refused(format!(
                "object {commit} is not a commit"
            )));
        }
        let tree = gix::objs::CommitRef::from_bytes(&data, from.object_hash())
            .map_err(git)?
            .tree();
        // Post-order over the trees: (id, depth, expanded).
        let mut stack = vec![(tree, 0usize, false)];
        let mut pending: std::collections::HashMap<ObjectId, Vec<u8>> = Default::default();
        while let Some((id, depth, expanded)) = stack.pop() {
            if expanded {
                let data = pending.remove(&id).expect("an expanded tree was read");
                out.push((id, Kind::Tree, data));
                continue;
            }
            if depth > MAX_TREE_DEPTH {
                return Err(GitError::TooLarge);
            }
            if has(id) || !seen.insert(id) {
                continue;
            }
            let (kind, tree_data) = fetch(id)?;
            if kind != Kind::Tree {
                return Err(GitError::Refused(format!("object {id} is not a tree")));
            }
            stack.push((id, depth, true));
            let tree =
                gix::objs::TreeRef::from_bytes(&tree_data, from.object_hash()).map_err(git)?;
            for entry in &tree.entries {
                let child = entry.oid.to_owned();
                match entry.mode.kind() {
                    EntryKind::Tree => stack.push((child, depth + 1, false)),
                    EntryKind::Commit => {}
                    _ => {
                        if !has(child) && seen.insert(child) {
                            let (kind, blob) = fetch(child)?;
                            out.push((child, kind, blob));
                        }
                    }
                }
            }
            pending.insert(id, tree_data);
        }
        out.push((commit, Kind::Commit, data));
    }
    Ok(out)
}

/// Whether `name` may be written to disk as one path component.
fn check_component(name: &[u8]) -> Result<(), GitError> {
    let bad = name.is_empty()
        || name == b"."
        || name == b".."
        || name.eq_ignore_ascii_case(b".git")
        || name.contains(&b'/')
        || name.contains(&0);
    if bad {
        return Err(GitError::Refused(format!(
            "unsafe path component {:?}",
            name.as_bstr()
        )));
    }
    Ok(())
}

/// Refuses a tree with an unsafe path component anywhere below it, without reading any blob.
fn check_tree_names(repo: &gix::Repository, tree: ObjectId, depth: usize) -> Result<(), GitError> {
    if depth > MAX_TREE_DEPTH {
        return Err(GitError::TooLarge);
    }
    for entry in read_tree(repo, tree)?.entries {
        check_component(entry.filename.as_ref())?;
        if entry.mode.is_tree() {
            check_tree_names(repo, entry.oid, depth + 1)?;
        }
    }
    Ok(())
}

/// Writes `commit`'s tree into `workdir` and writes the repository's index (`<git dir>/index`) to match, so
/// `git status` in `workdir` is clean once `HEAD` names `commit` (with `core.symlinks` and `core.filemode` false).
///
/// Every entry is written as a plain file, as git does with `core.symlinks` and `core.filemode` false: a symlink
/// (mode 120000) as a file whose text is the link's target, an executable without its executable bit. The VFS the agent
/// reads the working copy through refuses symlinks and has no modes, so a real symlink there would break every git
/// operation that walks the tree; the index keeps both modes, so commits keep them too.
///
/// `workdir` must be missing or empty (a `.git` directory is allowed): a file or symlink already there could
/// redirect a write outside it, so checkout refuses anything else. A tree with a `.`, `..` or `.git` path
/// component is refused before anything is written.
pub fn checkout(repo: &gix::Repository, commit: ObjectId, workdir: &Path) -> Result<(), GitError> {
    let tree = read_commit(repo, commit)?.tree;
    check_tree_names(repo, tree, 0)?;
    std::fs::create_dir_all(workdir)?;
    for entry in std::fs::read_dir(workdir)? {
        if entry?.file_name() != ".git" {
            return Err(GitError::Refused(
                "the checkout directory is not empty".into(),
            ));
        }
    }
    let mut index = repo.index_from_tree(&tree).map_err(git)?;
    let mut options = repo
        .checkout_options(gix::worktree::stack::state::attributes::Source::IdMapping)
        .map_err(git)?;
    options.destination_is_initially_empty = true;
    options.fs.symlink = false;
    options.fs.executable_bit = false;
    let objects = repo.objects.clone().into_arc()?;
    let interrupt = AtomicBool::new(false);
    let outcome = gix::worktree::state::checkout(
        &mut index,
        workdir,
        objects,
        &gix::progress::Discard,
        &gix::progress::Discard,
        &interrupt,
        options,
    )
    .map_err(git)?;
    if !outcome.errors.is_empty() || !outcome.collisions.is_empty() {
        return Err(GitError::Git(format!(
            "checkout wrote {} files with {} errors and {} collisions",
            outcome.files_updated,
            outcome.errors.len(),
            outcome.collisions.len()
        )));
    }
    index
        .write(Default::default(), gix::fs::SharedPermissions::default())
        .map_err(git)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// Runs `git` in `dir` with no user or system configuration and fixed identities.
    fn run(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("GIT_AUTHOR_NAME", "Ann Author")
            .env("GIT_AUTHOR_EMAIL", "ann@example.com")
            .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
            .env("GIT_COMMITTER_NAME", "Cy Committer")
            .env("GIT_COMMITTER_EMAIL", "cy@example.com")
            .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
            .output()
            .expect("git runs");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    fn init(dir: &Path) {
        run(dir, &["init", "-q", "-b", "main", "."]);
    }

    fn write(dir: &Path, rel: &str, text: &str) {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn commit(dir: &Path, message: &str) -> ObjectId {
        run(dir, &["add", "-A"]);
        run(dir, &["commit", "-q", "-m", message]);
        id(dir, "HEAD")
    }

    fn id(dir: &Path, rev: &str) -> ObjectId {
        ObjectId::from_hex(run(dir, &["rev-parse", rev]).as_bytes()).unwrap()
    }

    fn ten_lines() -> String {
        (1..=10).map(|n| format!("line {n}\n")).collect()
    }

    fn with_line(n: usize, text: &str) -> String {
        ten_lines()
            .lines()
            .enumerate()
            .map(|(i, l)| {
                if i + 1 == n {
                    format!("{text}\n")
                } else {
                    format!("{l}\n")
                }
            })
            .collect()
    }

    /// A repository with `a.ts` (ten lines) as the base, a branch commit `user` and a main commit `newbase`.
    struct Fixture {
        dir: tempfile::TempDir,
        user: ObjectId,
        newbase: ObjectId,
    }

    fn fixture(user_line: (usize, &str), newbase_line: (usize, &str)) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        init(dir.path());
        write(dir.path(), "a.ts", &ten_lines());
        commit(dir.path(), "base");
        run(dir.path(), &["checkout", "-q", "-b", "user"]);
        write(dir.path(), "a.ts", &with_line(user_line.0, user_line.1));
        let user = commit(dir.path(), "user change");
        run(dir.path(), &["checkout", "-q", "main"]);
        write(
            dir.path(),
            "a.ts",
            &with_line(newbase_line.0, newbase_line.1),
        );
        let newbase = commit(dir.path(), "new base");
        Fixture { dir, user, newbase }
    }

    fn blob_text(repo: &gix::Repository, commit: ObjectId, path: &str) -> String {
        match files_under(repo, commit, "").unwrap().remove(path) {
            Some(Entry::File { bytes }) => String::from_utf8(bytes).unwrap(),
            other => panic!("{path}: {other:?}"),
        }
    }

    #[test]
    fn cherry_pick_applies_non_overlapping_change() {
        let f = fixture((2, "user line"), (9, "new base line"));
        let repo = open_isolated(f.dir.path()).unwrap();
        let Picked::Commit(id) = cherry_pick(&repo, f.user, f.newbase).unwrap() else {
            panic!("expected a commit")
        };
        let text = blob_text(&repo, id, "a.ts");
        assert_eq!(
            text,
            with_line(9, "new base line").replace("line 2\n", "user line\n")
        );
        let commit = read_commit(&repo, id).unwrap();
        assert_eq!(commit.parents.as_slice(), &[f.newbase]);
        assert_eq!(commit.author.name, "Ann Author");
        assert_eq!(commit.message, "user change\n");
        assert_eq!(commit.committer.name, "PiDroid");
        // No ref moved.
        assert_eq!(id_of(f.dir.path(), "main"), f.newbase);
        assert_eq!(id_of(f.dir.path(), "user"), f.user);
    }

    fn id_of(dir: &Path, rev: &str) -> ObjectId {
        id(dir, rev)
    }

    #[test]
    fn cherry_pick_reports_conflict_paths() {
        let f = fixture((2, "user line"), (2, "base line"));
        let repo = open_isolated(f.dir.path()).unwrap();
        assert_eq!(
            cherry_pick(&repo, f.user, f.newbase).unwrap(),
            Picked::Conflict {
                paths: vec!["a.ts".to_string()]
            }
        );
    }

    #[test]
    fn cherry_pick_of_upstreamed_change_is_empty() {
        let f = fixture((2, "same"), (2, "same"));
        let repo = open_isolated(f.dir.path()).unwrap();
        assert_eq!(
            cherry_pick(&repo, f.user, f.newbase).unwrap(),
            Picked::Empty
        );
    }

    #[test]
    fn changed_files_outside_a_directory_are_counted_without_reading_blobs() {
        let dir = tempfile::tempdir().unwrap();
        init(dir.path());
        write(dir.path(), "runtime-js/src/a.ts", "a\n");
        write(dir.path(), "runtime-js/package.json", "{}\n");
        write(dir.path(), "README.md", "r\n");
        write(dir.path(), "docs/x.md", "x\n");
        write(dir.path(), "docs/y.md", "y\n");
        let one = commit(dir.path(), "one");
        write(dir.path(), "runtime-js/src/a.ts", "A\n");
        write(dir.path(), "runtime-js/src/new.ts", "n\n");
        write(dir.path(), "runtime-js/package.json", "{ }\n");
        write(dir.path(), "runtime-js/NOTES.md", "n\n");
        write(dir.path(), "docs/x.md", "X\n");
        write(dir.path(), "newdir/deep/f.md", "f\n");
        write(dir.path(), "newdir/g.md", "g\n");
        std::fs::remove_file(dir.path().join("README.md")).unwrap();
        let two = commit(dir.path(), "two");
        let repo = open_isolated(dir.path()).unwrap();
        // package.json, NOTES.md, docs/x.md, README.md, newdir/deep/f.md, newdir/g.md; src is skipped.
        assert_eq!(
            changed_files_outside(&repo, one, two, "runtime-js/src").unwrap(),
            6
        );
        assert_eq!(
            changed_files_outside(&repo, two, one, "runtime-js/src").unwrap(),
            6
        );
        assert_eq!(
            changed_files_outside(&repo, one, one, "runtime-js/src").unwrap(),
            0
        );
    }

    #[test]
    fn changed_paths_lists_every_file_that_differs() {
        let dir = tempfile::tempdir().unwrap();
        init(dir.path());
        write(dir.path(), "runtime-js/src/a.ts", "a\n");
        write(dir.path(), "README.md", "r\n");
        write(dir.path(), "docs/x.md", "x\n");
        let one = commit(dir.path(), "one");
        write(dir.path(), "runtime-js/src/a.ts", "A\n");
        write(dir.path(), "newdir/deep/f.md", "f\n");
        std::fs::remove_file(dir.path().join("README.md")).unwrap();
        let two = commit(dir.path(), "two");
        let repo = open_isolated(dir.path()).unwrap();
        assert_eq!(
            changed_paths(&repo, one, two).unwrap(),
            ["README.md", "newdir/deep/f.md", "runtime-js/src/a.ts"]
        );
        assert!(changed_paths(&repo, one, one).unwrap().is_empty());
    }

    #[test]
    fn a_replayed_commit_is_the_same_every_time() {
        let f = fixture((2, "user line"), (9, "new base line"));
        let repo = open_isolated(f.dir.path()).unwrap();
        let first = cherry_pick(&repo, f.user, f.newbase).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        assert_eq!(cherry_pick(&repo, f.user, f.newbase).unwrap(), first);
        let Picked::Commit(id) = first else {
            panic!("expected a commit")
        };
        let commit = read_commit(&repo, id).unwrap();
        let original = read_commit(&repo, f.user).unwrap();
        assert_eq!(commit.committer.name, REPLAY_COMMITTER.0);
        assert_eq!(commit.committer.email, REPLAY_COMMITTER.1);
        assert_eq!(commit.committer.time, original.committer.time);
    }

    #[test]
    fn missing_objects_are_listed_dependencies_first() {
        let f = fixture((2, "user line"), (9, "new base line"));
        let repo = open_isolated(f.dir.path()).unwrap();
        let Picked::Commit(picked) = cherry_pick(&repo, f.user, f.newbase).unwrap() else {
            panic!("expected a commit")
        };
        // Another repository that has the new base and nothing else.
        let other = tempfile::tempdir().unwrap();
        init(other.path());
        run(
            other.path(),
            &["fetch", "-q", &f.dir.path().to_string_lossy(), "main"],
        );
        let into = open_isolated(other.path()).unwrap();
        assert!(into.has_object(f.newbase));
        let has = |id: ObjectId| into.has_object(id);
        let objects = missing_objects(&repo, &has, &[picked], ImportCaps::default()).unwrap();
        // The merged blob, the tree, the commit.
        let kinds: Vec<Kind> = objects.iter().map(|o| o.1).collect();
        assert_eq!(kinds, [Kind::Blob, Kind::Tree, Kind::Commit]);
        assert_eq!(objects[2].0, picked);
        for (id, kind, data) in &objects {
            assert_eq!(into.write_buf(*kind, data).unwrap(), *id);
        }
        assert!(read_commit(&into, picked).is_ok());
        let has = |id: ObjectId| into.has_object(id);
        assert!(
            missing_objects(&repo, &has, &[picked], ImportCaps::default())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_non_directory_on_a_path_is_named() {
        let dir = tempfile::tempdir().unwrap();
        init(dir.path());
        write(dir.path(), "runtime-js/src/a.ts", "a\n");
        let ok = commit(dir.path(), "ok");
        std::fs::remove_dir_all(dir.path().join("runtime-js/src")).unwrap();
        std::os::unix::fs::symlink("elsewhere", dir.path().join("runtime-js/src")).unwrap();
        let linked = commit(dir.path(), "linked");
        let repo = open_isolated(dir.path()).unwrap();
        assert_eq!(non_tree_on_path(&repo, ok, "runtime-js/src").unwrap(), None);
        assert_eq!(
            non_tree_on_path(&repo, linked, "runtime-js/src").unwrap(),
            Some(("runtime-js/src".to_string(), "symlink"))
        );
        assert_eq!(non_tree_on_path(&repo, ok, "nope/src").unwrap(), None);
    }

    #[test]
    fn files_under_marks_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        init(dir.path());
        write(dir.path(), "runtime-js/src/a.ts", "a\n");
        write(dir.path(), "runtime-js/src/sub/b.ts", "b\n");
        write(dir.path(), "runtime-js/src/run.sh", "#!/bin/sh\n");
        write(dir.path(), "other.txt", "x\n");
        std::os::unix::fs::symlink("a.ts", dir.path().join("runtime-js/src/link.ts")).unwrap();
        std::fs::set_permissions(
            dir.path().join("runtime-js/src/run.sh"),
            std::os::unix::fs::PermissionsExt::from_mode(0o755),
        )
        .unwrap();
        let c = commit(dir.path(), "tree");
        let repo = open_isolated(dir.path()).unwrap();
        let files = files_under(&repo, c, "runtime-js/src").unwrap();
        assert_eq!(
            files["a.ts"],
            Entry::File {
                bytes: b"a\n".to_vec()
            }
        );
        assert_eq!(
            files["sub/b.ts"],
            Entry::File {
                bytes: b"b\n".to_vec()
            }
        );
        assert_eq!(files["link.ts"], Entry::Other { kind: "symlink" });
        assert_eq!(files["run.sh"], Entry::Other { kind: "executable" });
        assert_eq!(files.len(), 4);
        assert!(files_under(&repo, c, "nope").unwrap().is_empty());
    }

    #[test]
    fn first_parent_chain_orders_and_refuses_merges() {
        let dir = tempfile::tempdir().unwrap();
        init(dir.path());
        write(dir.path(), "a", "1\n");
        let c1 = commit(dir.path(), "c1");
        write(dir.path(), "a", "2\n");
        let c2 = commit(dir.path(), "c2");
        write(dir.path(), "a", "3\n");
        let c3 = commit(dir.path(), "c3");
        let repo = open_isolated(dir.path()).unwrap();
        assert_eq!(first_parent_chain(&repo, c1, c3, 10).unwrap(), vec![c2, c3]);
        assert!(matches!(
            first_parent_chain(&repo, c1, c3, 1),
            Err(GitError::TooLarge)
        ));
        assert!(is_ancestor(&repo, c1, c3, 10).unwrap());
        assert!(!is_ancestor(&repo, c3, c1, 10).unwrap());

        run(
            dir.path(),
            &["checkout", "-q", "-b", "side", &c1.to_string()],
        );
        write(dir.path(), "b", "side\n");
        let side = commit(dir.path(), "side");
        run(dir.path(), &["checkout", "-q", "main"]);
        run(
            dir.path(),
            &["merge", "-q", "--no-ff", "-m", "merge", "side"],
        );
        let merge = id(dir.path(), "HEAD");
        let repo = open_isolated(dir.path()).unwrap();
        assert!(matches!(
            first_parent_chain(&repo, c1, merge, 10),
            Err(GitError::MergeCommit(m)) if m == merge
        ));
        assert!(matches!(
            cherry_pick(&repo, merge, c3),
            Err(GitError::MergeCommit(_))
        ));
        assert!(is_ancestor(&repo, side, merge, 10).unwrap());
        assert!(matches!(
            first_parent_chain(&repo, side, c3, 10),
            Err(GitError::NotFound)
        ));
    }

    #[test]
    fn import_copies_commits_and_respects_caps() {
        let from_dir = tempfile::tempdir().unwrap();
        init(from_dir.path());
        write(from_dir.path(), "a.ts", "a\n");
        let base = commit(from_dir.path(), "base");
        write(from_dir.path(), "dir/b.ts", "b\n");
        let c2 = commit(from_dir.path(), "c2");
        write(from_dir.path(), "a.ts", "a2\n");
        let c3 = commit(from_dir.path(), "c3");

        let into_dir = tempfile::tempdir().unwrap();
        run(into_dir.path(), &["init", "-q", "--bare", "."]);
        let from = open_isolated(from_dir.path()).unwrap();
        let into = open_isolated(into_dir.path()).unwrap();
        // The store already has the base commit (as a clone of the shipped pack would).
        assert_eq!(
            import(
                &from,
                &into,
                base,
                ObjectId::null(from.object_hash()),
                ImportCaps::default()
            )
            .unwrap(),
            vec![base]
        );
        let commits = import(&from, &into, c3, base, ImportCaps::default()).unwrap();
        assert_eq!(commits, vec![c2, c3]);
        assert_eq!(blob_text(&into, c3, "a.ts"), "a2\n");
        assert_eq!(blob_text(&into, c3, "dir/b.ts"), "b\n");

        // Caps: a commit count, an object size and a total.
        let other = tempfile::tempdir().unwrap();
        run(other.path(), &["init", "-q", "--bare", "."]);
        let other = open_isolated(other.path()).unwrap();
        let caps = ImportCaps {
            max_commits: 1,
            ..ImportCaps::default()
        };
        assert!(matches!(
            import(&from, &other, c3, base, caps),
            Err(GitError::TooLarge)
        ));
        let caps = ImportCaps {
            max_total: 3,
            ..ImportCaps::default()
        };
        assert!(matches!(
            import(&from, &other, c3, base, caps),
            Err(GitError::TooLarge)
        ));
    }

    #[test]
    fn import_respects_caps() {
        let from_dir = tempfile::tempdir().unwrap();
        init(from_dir.path());
        write(from_dir.path(), "a.ts", "a\n");
        let base = commit(from_dir.path(), "base");
        std::fs::write(from_dir.path().join("big.bin"), vec![7u8; 17 << 20]).unwrap();
        let big = commit(from_dir.path(), "big");
        let into_dir = tempfile::tempdir().unwrap();
        run(into_dir.path(), &["init", "-q", "--bare", "."]);
        let from = open_isolated(from_dir.path()).unwrap();
        let into = open_isolated(into_dir.path()).unwrap();
        import(
            &from,
            &into,
            base,
            ObjectId::null(from.object_hash()),
            ImportCaps::default(),
        )
        .unwrap();
        assert!(matches!(
            import(&from, &into, big, base, ImportCaps::default()),
            Err(GitError::TooLarge)
        ));
    }

    #[test]
    fn import_refuses_a_corrupt_object() {
        let from_dir = tempfile::tempdir().unwrap();
        init(from_dir.path());
        write(from_dir.path(), "a.ts", "aaaa\n");
        let base = commit(from_dir.path(), "base");
        write(from_dir.path(), "b.ts", "bbbb\n");
        let c2 = commit(from_dir.path(), "c2");
        // Put a different blob's loose object under b.ts's id.
        let b = run(from_dir.path(), &["rev-parse", "HEAD:b.ts"]);
        let a = run(from_dir.path(), &["rev-parse", "HEAD:a.ts"]);
        let objects = from_dir.path().join(".git/objects");
        let b_path = objects.join(&b[..2]).join(&b[2..]);
        let a_path = objects.join(&a[..2]).join(&a[2..]);
        std::fs::set_permissions(&b_path, std::os::unix::fs::PermissionsExt::from_mode(0o644))
            .unwrap();
        std::fs::copy(a_path, b_path).unwrap();
        let into_dir = tempfile::tempdir().unwrap();
        run(into_dir.path(), &["init", "-q", "--bare", "."]);
        let from = open_isolated(from_dir.path()).unwrap();
        let into = open_isolated(into_dir.path()).unwrap();
        import(
            &from,
            &into,
            base,
            ObjectId::null(from.object_hash()),
            ImportCaps::default(),
        )
        .unwrap();
        assert!(matches!(
            import(&from, &into, c2, base, ImportCaps::default()),
            Err(GitError::Refused(_))
        ));
    }

    #[test]
    fn open_refuses_symlinked_git_dir() {
        let real = tempfile::tempdir().unwrap();
        init(real.path());
        write(real.path(), "a", "1\n");
        commit(real.path(), "c");

        // A working tree whose `.git` is a symlink.
        let outer = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(real.path().join(".git"), outer.path().join(".git")).unwrap();
        assert!(matches!(
            open_isolated(outer.path()),
            Err(GitError::Refused(_))
        ));
        // A working tree whose `.git` is a file (a gitfile).
        let filed = tempfile::tempdir().unwrap();
        std::fs::write(
            filed.path().join(".git"),
            format!("gitdir: {}\n", real.path().join(".git").display()),
        )
        .unwrap();
        assert!(matches!(
            open_isolated(filed.path()),
            Err(GitError::Refused(_))
        ));
        // The path itself a symlink.
        let link = outer.path().join("link");
        std::os::unix::fs::symlink(real.path(), &link).unwrap();
        assert!(matches!(open_isolated(&link), Err(GitError::Refused(_))));
        // Alternates are refused.
        let alt = tempfile::tempdir().unwrap();
        run(alt.path(), &["init", "-q", "--bare", "."]);
        std::fs::write(alt.path().join("objects/info/alternates"), "/elsewhere\n").unwrap();
        assert!(matches!(
            open_isolated(alt.path()),
            Err(GitError::Refused(_))
        ));
        // The honest case opens.
        open_isolated(real.path()).unwrap();
    }

    #[test]
    fn checkout_writes_tree_and_index() {
        let src = tempfile::tempdir().unwrap();
        init(src.path());
        write(src.path(), "runtime-js/src/a.ts", "a\n");
        write(src.path(), "runtime-js/src/sub/b.ts", "b\n");
        write(src.path(), "top.md", "top\n");
        let c = commit(src.path(), "tree");

        let dst = tempfile::tempdir().unwrap();
        init(dst.path());
        let from = open_isolated(src.path()).unwrap();
        let into = open_isolated(dst.path()).unwrap();
        import(
            &from,
            &into,
            c,
            ObjectId::null(from.object_hash()),
            ImportCaps::default(),
        )
        .unwrap();
        checkout(&into, c, dst.path()).unwrap();
        run(
            dst.path(),
            &["update-ref", "refs/heads/main", &c.to_string()],
        );
        assert_eq!(
            std::fs::read_to_string(dst.path().join("runtime-js/src/sub/b.ts")).unwrap(),
            "b\n"
        );
        assert_eq!(run(dst.path(), &["status", "--porcelain"]), "");
        assert_eq!(run(dst.path(), &["ls-files"]).lines().count(), 3);
    }

    /// Writes a root commit whose root tree holds `entries` (name, mode, id), without git's own path checks.
    fn hostile_commit(repo: &gix::Repository, entries: &[(&str, EntryKind, ObjectId)]) -> ObjectId {
        let mut list: Vec<gix::objs::tree::Entry> = entries
            .iter()
            .map(|(name, kind, oid)| gix::objs::tree::Entry {
                mode: (*kind).into(),
                filename: (*name).into(),
                oid: *oid,
            })
            .collect();
        list.sort();
        let tree = repo
            .write_object(gix::objs::Tree { entries: list })
            .unwrap()
            .detach();
        let sig = gix::actor::Signature {
            name: "t".into(),
            email: "t@example.com".into(),
            time: gix::date::Time::now_utc(),
        };
        let commit = gix::objs::Commit {
            tree,
            parents: Default::default(),
            author: sig.clone(),
            committer: sig,
            encoding: None,
            message: "hostile\n".into(),
            extra_headers: Vec::new(),
        };
        repo.write_object(&commit).unwrap().detach()
    }

    #[test]
    fn open_refuses_commondir() {
        let real = tempfile::tempdir().unwrap();
        init(real.path());
        std::fs::write(real.path().join(".git/commondir"), "/elsewhere/.git\n").unwrap();
        assert!(matches!(
            open_isolated(real.path()),
            Err(GitError::Refused(_))
        ));
        assert!(matches!(
            open_isolated(&real.path().join(".git")),
            Err(GitError::Refused(_))
        ));
    }

    #[test]
    fn unsafe_path_components_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        init(dir.path());
        let repo = open_isolated(dir.path()).unwrap();
        let blob = repo.write_blob(b"x").unwrap().detach();
        for name in [".git", ".GIT", "..", "."] {
            let c = hostile_commit(&repo, &[(name, EntryKind::Blob, blob)]);
            assert!(
                matches!(files_under(&repo, c, ""), Err(GitError::Refused(_))),
                "{name}"
            );
            let out = tempfile::tempdir().unwrap();
            assert!(
                matches!(checkout(&repo, c, out.path()), Err(GitError::Refused(_))),
                "{name}"
            );
            assert_eq!(std::fs::read_dir(out.path()).unwrap().count(), 0, "{name}");
        }
        // Nested below a directory too.
        let inner = repo
            .write_object(gix::objs::Tree {
                entries: vec![gix::objs::tree::Entry {
                    mode: EntryKind::Blob.into(),
                    filename: ".git".into(),
                    oid: blob,
                }],
            })
            .unwrap()
            .detach();
        let c = hostile_commit(&repo, &[("sub", EntryKind::Tree, inner)]);
        assert!(matches!(
            files_under(&repo, c, ""),
            Err(GitError::Refused(_))
        ));
        let out = tempfile::tempdir().unwrap();
        assert!(matches!(
            checkout(&repo, c, out.path()),
            Err(GitError::Refused(_))
        ));
    }

    #[test]
    fn checkout_refuses_a_dirty_workdir_with_a_symlink() {
        let dir = tempfile::tempdir().unwrap();
        init(dir.path());
        let repo = open_isolated(dir.path()).unwrap();
        let blob = repo.write_blob(b"x").unwrap().detach();
        let sub = repo
            .write_object(gix::objs::Tree {
                entries: vec![gix::objs::tree::Entry {
                    mode: EntryKind::Blob.into(),
                    filename: "f".into(),
                    oid: blob,
                }],
            })
            .unwrap()
            .detach();
        let c = hostile_commit(&repo, &[("link", EntryKind::Tree, sub)]);
        let outside = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), work.path().join("link")).unwrap();
        assert!(matches!(
            checkout(&repo, c, work.path()),
            Err(GitError::Refused(_))
        ));
        assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
    }

    #[test]
    fn object_caps_apply_to_every_kind_before_reading() {
        let from_dir = tempfile::tempdir().unwrap();
        init(from_dir.path());
        for n in 0..20 {
            write(from_dir.path(), &format!("f{n}.ts"), "some text\n");
        }
        let tip = commit(from_dir.path(), "many files");
        let into_dir = tempfile::tempdir().unwrap();
        run(into_dir.path(), &["init", "-q", "--bare", "."]);
        let from = open_isolated(from_dir.path()).unwrap();
        let into = open_isolated(into_dir.path()).unwrap();
        let null = ObjectId::null(from.object_hash());
        // The root tree (about 700 bytes) is over a 100-byte object cap.
        let caps = ImportCaps {
            max_object: 100,
            ..ImportCaps::default()
        };
        assert!(matches!(
            import(&from, &into, tip, null, caps),
            Err(GitError::TooLarge)
        ));
        // Commit and tree bytes count toward the total (the blobs alone are 200 bytes).
        let caps = ImportCaps {
            max_total: 250,
            ..ImportCaps::default()
        };
        assert!(matches!(
            import(&from, &into, tip, null, caps),
            Err(GitError::TooLarge)
        ));
        import(&from, &into, tip, null, ImportCaps::default()).unwrap();
    }

    #[test]
    fn cherry_pick_runs_no_merge_driver_the_configuration_names() {
        let f = fixture((2, "user line"), (9, "new base line"));
        let marker = f.dir.path().join("driver-ran");
        let command = format!("touch {} && false", marker.display());
        run(f.dir.path(), &["config", "merge.default", "evil"]);
        run(f.dir.path(), &["config", "merge.evil.driver", &command]);
        run(f.dir.path(), &["config", "merge.other.driver", &command]);
        let attributes = f.dir.path().join("attributes");
        std::fs::write(&attributes, "* merge=other\n").unwrap();
        run(
            f.dir.path(),
            &[
                "config",
                "core.attributesFile",
                &attributes.to_string_lossy(),
            ],
        );
        std::fs::create_dir_all(f.dir.path().join(".git/info")).unwrap();
        std::fs::write(f.dir.path().join(".git/info/attributes"), "* merge=evil\n").unwrap();
        let repo = open_isolated(f.dir.path()).unwrap();
        // gix itself, with this configuration, runs the driver.
        let options = repo.tree_merge_options().unwrap();
        let picked = read_commit(&repo, f.user).unwrap();
        let parent = read_commit(&repo, picked.parents[0]).unwrap();
        let onto = read_commit(&repo, f.newbase).unwrap();
        let _ = repo.merge_trees(
            parent.tree,
            onto.tree,
            picked.tree,
            Default::default(),
            options,
        );
        assert!(
            marker.exists(),
            "the configured driver runs in a plain gix merge"
        );
        std::fs::remove_file(&marker).unwrap();
        // The cherry-pick merges with the built-in text driver.
        let Picked::Commit(id) = cherry_pick(&repo, f.user, f.newbase).unwrap() else {
            panic!("expected a commit")
        };
        assert!(!marker.exists(), "a configured merge driver ran");
        assert_eq!(
            blob_text(&repo, id, "a.ts"),
            with_line(9, "new base line").replace("line 2\n", "user line\n")
        );
    }

    /// A tree of `n` entries named `e0`.. that all point to `id` with `kind`.
    fn fan(repo: &gix::Repository, n: usize, kind: EntryKind, id: ObjectId) -> ObjectId {
        let mut entries: Vec<gix::objs::tree::Entry> = (0..n)
            .map(|i| gix::objs::tree::Entry {
                mode: kind.into(),
                filename: format!("e{i}").into(),
                oid: id,
            })
            .collect();
        entries.sort();
        repo.write_object(gix::objs::Tree { entries })
            .unwrap()
            .detach()
    }

    #[test]
    fn a_tree_that_repeats_one_subtree_is_refused_without_walking_it_all() {
        let dir = tempfile::tempdir().unwrap();
        init(dir.path());
        let repo = open_isolated(dir.path()).unwrap();
        let blob = repo.write_blob(vec![b'x'; 1024]).unwrap().detach();
        // 1,000 x 1,000 x 1,000 files of 1 KiB in a few hundred KB of trees.
        let leaves = fan(&repo, 1000, EntryKind::Blob, blob);
        let middle = fan(&repo, 1000, EntryKind::Tree, leaves);
        let top = fan(&repo, 1000, EntryKind::Tree, middle);
        let huge = hostile_commit(&repo, &[("src", EntryKind::Tree, top)]);
        let empty = hostile_commit(&repo, &[]);
        let started = std::time::Instant::now();
        assert!(matches!(
            files_under(&repo, huge, "src"),
            Err(GitError::TooLarge)
        ));
        assert!(matches!(
            changed_paths(&repo, empty, huge),
            Err(GitError::TooLarge)
        ));
        assert!(matches!(
            changed_files_outside(&repo, empty, huge, "other"),
            Err(GitError::TooLarge)
        ));
        // The merge a cherry-pick makes is walked with the same caps before gix diffs it.
        assert!(matches!(
            cherry_pick(&repo, huge, empty),
            Err(GitError::TooLarge)
        ));
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
        // Many files that fit the caps are read.
        let small = hostile_commit(&repo, &[("src", EntryKind::Tree, leaves)]);
        assert_eq!(files_under(&repo, small, "src").unwrap().len(), 1000);
        assert_eq!(changed_paths(&repo, empty, small).unwrap().len(), 1000);
    }

    #[test]
    fn checkout_writes_symlinks_and_executables_as_plain_files() {
        let src = tempfile::tempdir().unwrap();
        init(src.path());
        write(src.path(), "a.ts", "a\n");
        write(src.path(), "run.sh", "#!/bin/sh\n");
        std::os::unix::fs::symlink("a.ts", src.path().join("link")).unwrap();
        run(src.path(), &["add", "-A"]);
        run(src.path(), &["update-index", "--chmod=+x", "run.sh"]);
        run(src.path(), &["commit", "-q", "-m", "modes"]);
        let c = id(src.path(), "HEAD");

        let dst = tempfile::tempdir().unwrap();
        init(dst.path());
        run(dst.path(), &["config", "core.symlinks", "false"]);
        run(dst.path(), &["config", "core.filemode", "false"]);
        let from = open_isolated(src.path()).unwrap();
        let into = open_isolated(dst.path()).unwrap();
        let null = ObjectId::null(from.object_hash());
        import(&from, &into, c, null, ImportCaps::default()).unwrap();
        checkout(&into, c, dst.path()).unwrap();
        run(
            dst.path(),
            &["update-ref", "refs/heads/main", &c.to_string()],
        );
        let link = std::fs::symlink_metadata(dst.path().join("link")).unwrap();
        assert!(link.is_file(), "the symlink is a plain file");
        assert_eq!(
            std::fs::read_to_string(dst.path().join("link")).unwrap(),
            "a.ts"
        );
        use std::os::unix::fs::PermissionsExt;
        let script = std::fs::metadata(dst.path().join("run.sh")).unwrap();
        assert_eq!(script.permissions().mode() & 0o111, 0);
        // The index keeps both modes, and git sees a clean tree.
        let staged = run(dst.path(), &["ls-files", "-s"]);
        assert!(staged.contains("120000 "), "{staged}");
        assert!(staged.contains("100755 "), "{staged}");
        assert_eq!(run(dst.path(), &["status", "--porcelain"]), "");
    }

    #[test]
    fn files_under_refuses_an_oversized_blob() {
        let dir = tempfile::tempdir().unwrap();
        init(dir.path());
        std::fs::write(dir.path().join("big.bin"), vec![7u8; 17 << 20]).unwrap();
        let c = commit(dir.path(), "big");
        let repo = open_isolated(dir.path()).unwrap();
        assert!(matches!(files_under(&repo, c, ""), Err(GitError::TooLarge)));
    }
}
