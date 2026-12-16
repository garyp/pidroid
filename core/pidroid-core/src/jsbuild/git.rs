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

impl Default for ImportCaps {
    fn default() -> Self {
        ImportCaps {
            max_commits: 1000,
            max_object: 16 << 20,
            max_total: 64 << 20,
        }
    }
}

/// Depth limit for tree recursion (git itself has none; real source trees are far shallower).
const MAX_TREE_DEPTH: usize = 64;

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
    let options = gix::open::Options::isolated().open_path_as_is(true);
    gix::open_opts(dir, options).map_err(git)
}

/// Reads an object and checks that its content hashes to `id`.
fn read_verified(repo: &gix::Repository, id: ObjectId) -> Result<(Kind, Vec<u8>), GitError> {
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
    Ok((object.kind, object.data.clone()))
}

fn read_kind(repo: &gix::Repository, id: ObjectId, want: Kind) -> Result<Vec<u8>, GitError> {
    let (kind, data) = read_verified(repo, id)?;
    if kind != want {
        return Err(GitError::Refused(format!(
            "object {id} is a {kind}, not a {want}"
        )));
    }
    Ok(data)
}

fn read_commit(repo: &gix::Repository, id: ObjectId) -> Result<gix::objs::Commit, GitError> {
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
/// their path relative to `prefix`. A missing `prefix` gives an empty map.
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
    collect_files(repo, tree_id, "", 0, &mut out)?;
    Ok(out)
}

fn collect_files(
    repo: &gix::Repository,
    tree_id: ObjectId,
    dir: &str,
    depth: usize,
    out: &mut BTreeMap<String, Entry>,
) -> Result<(), GitError> {
    if depth > MAX_TREE_DEPTH {
        return Err(GitError::TooLarge);
    }
    for entry in read_tree(repo, tree_id)?.entries {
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
            EntryKind::Tree => collect_files(repo, entry.oid, &path, depth + 1, out)?,
            EntryKind::Blob => {
                let bytes = read_kind(repo, entry.oid, Kind::Blob)?;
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

/// Applies `commit`'s change onto `onto` (a three-way merge of the commit's parent tree, `onto`'s tree and the
/// commit's tree) and writes the result as a commit with the original author and message and the committer PiDroid.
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
    let committer = gix::actor::Signature {
        name: "PiDroid".into(),
        email: "pidroid@localhost".into(),
        time: gix::date::Time::now_utc(),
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

struct Copier<'a> {
    from: &'a gix::Repository,
    into: &'a gix::Repository,
    caps: ImportCaps,
    total: u64,
}

impl Copier<'_> {
    /// Copies one object unless `into` has it; returns its content when it was copied.
    fn copy(&mut self, id: ObjectId) -> Result<Option<(Kind, Vec<u8>)>, GitError> {
        if self.into.has_object(id) {
            return Ok(None);
        }
        let header = self.from.find_header(id).map_err(|_| GitError::NotFound)?;
        let size = header.size();
        if size > self.caps.max_object || self.total.saturating_add(size) > self.caps.max_total {
            return Err(GitError::TooLarge);
        }
        let (kind, data) = read_verified(self.from, id)?;
        self.total += data.len() as u64;
        let written = self.into.write_buf(kind, &data).map_err(git)?;
        if written != id {
            return Err(GitError::Refused(format!(
                "object {id} was written as {written}"
            )));
        }
        Ok(Some((kind, data)))
    }

    /// A tree's children first, then the tree, so a tree in `into` always has everything below it.
    fn copy_tree(&mut self, id: ObjectId, depth: usize) -> Result<(), GitError> {
        if depth > MAX_TREE_DEPTH {
            return Err(GitError::TooLarge);
        }
        if self.into.has_object(id) {
            return Ok(());
        }
        let tree = read_tree(self.from, id)?;
        for entry in &tree.entries {
            match entry.mode.kind() {
                EntryKind::Tree => self.copy_tree(entry.oid, depth + 1)?,
                EntryKind::Commit => {}
                _ => {
                    self.copy(entry.oid)?;
                }
            }
        }
        self.copy(id)?;
        Ok(())
    }
}

/// Copies the objects of the commits reachable from `tip` and not from `stop` (whose own objects `into` already
/// has) into `into`, each checked against its hash and the `caps`. Returns the commits, parents before children.
/// Parents are written before a commit and its tree before it, so a commit in `into` is always complete.
pub fn import(
    from: &gix::Repository,
    into: &gix::Repository,
    tip: ObjectId,
    stop: ObjectId,
    caps: ImportCaps,
) -> Result<Vec<ObjectId>, GitError> {
    // Post-order walk: a commit is listed after all its parents.
    let mut order: Vec<ObjectId> = Vec::new();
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
        stack.push((id, true));
        for parent in read_commit(from, id)?.parents.iter().rev() {
            stack.push((*parent, false));
        }
    }
    let mut copier = Copier {
        from,
        into,
        caps,
        total: 0,
    };
    for id in &order {
        let tree = read_commit(from, *id)?.tree;
        copier.copy_tree(tree, 0)?;
        copier.copy(*id)?;
    }
    Ok(order)
}

/// Writes `commit`'s tree into `workdir` and writes the repository's index (`<git dir>/index`) to match, so
/// `git status` in `workdir` is clean once `HEAD` names `commit`. Existing files are overwritten.
pub fn checkout(repo: &gix::Repository, commit: ObjectId, workdir: &Path) -> Result<(), GitError> {
    let tree = read_commit(repo, commit)?.tree;
    std::fs::create_dir_all(workdir)?;
    let mut index = repo.index_from_tree(&tree).map_err(git)?;
    let mut options = repo
        .checkout_options(gix::worktree::stack::state::attributes::Source::IdMapping)
        .map_err(git)?;
    options.overwrite_existing = true;
    options.destination_is_initially_empty = false;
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

    /// A repository with `a.ts` (ten lines) as `base`, a branch commit `user` and a main commit `newbase`.
    struct Fixture {
        dir: tempfile::TempDir,
        base: ObjectId,
        user: ObjectId,
        newbase: ObjectId,
    }

    fn fixture(user_line: (usize, &str), newbase_line: (usize, &str)) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        init(dir.path());
        write(dir.path(), "a.ts", &ten_lines());
        let base = commit(dir.path(), "base");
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
        Fixture {
            dir,
            base,
            user,
            newbase,
        }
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
}
