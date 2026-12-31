//! What a kept version of PiDroid's own code changes: its changes and their diffs, read from Rust's source store and
//! the version's record alone. Design: `docs/superpowers/specs/2026-12-29-own-code-changes-and-pull-requests-design.md`
//! sections 3 and 4.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use gix::objs::tree::EntryKind;
use gix::ObjectId;

use super::generations::{Change, GenMeta};
use super::git::{self, GitError};
use super::reconcile::MAX_COMMITS;
use super::{list_generations, repo, InstallError};
use crate::review::diff::Files;

mod patch;
pub use patch::patch_file;

/// Where [`release_of`] reads the release's name from.
const VERSION_FILE: &str = "ui/android/app/build.gradle.kts";

/// The longest a line-count diff of one file may search before it settles for a coarser answer.
const DIFF_TIMEOUT: Duration = Duration::from_millis(500);

/// What an app update did to a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moved {
    /// The version holds the commit the user approved.
    No,
    /// Carried over with the same lines added and removed.
    Same,
    /// Carried over, and its lines differ.
    Changed,
    /// The new PiDroid already has it.
    Dropped,
    /// Something of it cannot be read from the store, so it cannot be checked.
    Unreadable,
}

/// What happened to a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileChange {
    Added,
    Changed,
    Deleted,
    /// The kind of entry changed, with or without the content: what the file is now.
    Executable,
    NotExecutable,
    Symlink,
    File,
    Submodule,
}

impl FileChange {
    /// What a diff says of a change of kind, which its lines do not show.
    fn note(self) -> Option<&'static str> {
        match self {
            Self::Added | Self::Changed | Self::Deleted => None,
            Self::Executable => Some("This file is now executable."),
            Self::NotExecutable => Some("This file is no longer executable."),
            Self::Symlink => Some("This file is now a symbolic link."),
            Self::File => Some("This file is now a regular file."),
            Self::Submodule => Some("This file is now a submodule."),
        }
    }
}

/// One file a change touches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileStat {
    /// From the repository's root. Untrusted.
    pub path: String,
    pub change: FileChange,
    /// Lines added and removed; 0 for a binary file.
    pub added: u64,
    pub removed: u64,
    pub binary: bool,
}

/// One change of a version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeDetail {
    /// The commit the version holds, `None` for a dropped change.
    pub commit: Option<String>,
    /// The commit the user approved.
    pub approved: String,
    /// The first line of the message, and the whole of it, of the commit shown (the held one, else the approved one).
    /// Untrusted.
    pub subject: String,
    pub message: String,
    pub time_ms: u64,
    pub moved: Moved,
    /// The files of the commit shown.
    pub files: Vec<FileStat>,
    /// The files of the approved commit, for a [`Moved::Changed`] change; empty otherwise.
    pub approved_files: Vec<FileStat>,
    /// For a [`Moved::Changed`] change, the paths of the files it changes differently from the approved commit; empty
    /// otherwise.
    pub differing_files: Vec<String>,
}

/// What a version changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionDetail {
    /// The release the version is on: its version name, else the shipped commit's first 12 hex digits.
    pub release: String,
    /// Newest first.
    pub changes: Vec<ChangeDetail>,
    /// The whole version against the shipped commit.
    pub files: Vec<FileStat>,
}

/// The two sides of one file's diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DiffSides {
    /// What a change of kind made the file, which the lines do not show.
    pub note: Option<&'static str>,
    /// The file alone, or nothing on the side that does not have it.
    pub old: Files,
    pub new: Files,
}

fn read_error(e: GitError) -> String {
    format!("PiDroid could not read this version's source: {e}")
}

fn id_of(hex: &str) -> Result<ObjectId, String> {
    ObjectId::from_hex(hex.as_bytes())
        .map_err(|_| "This version's record does not name a commit.".into())
}

pub(super) struct Source {
    pub(super) store: gix::Repository,
}

/// A commit's change to one path: the entry before and after.
struct Sides {
    old: Option<(ObjectId, EntryKind)>,
    new: Option<(ObjectId, EntryKind)>,
}

impl Sides {
    fn change(&self) -> FileChange {
        match (&self.old, &self.new) {
            (None, _) => FileChange::Added,
            (_, None) => FileChange::Deleted,
            (Some((_, old)), Some((_, new))) if old != new => match new {
                EntryKind::BlobExecutable => FileChange::Executable,
                EntryKind::Link => FileChange::Symlink,
                EntryKind::Commit => FileChange::Submodule,
                _ if *old == EntryKind::BlobExecutable => FileChange::NotExecutable,
                _ => FileChange::File,
            },
            _ => FileChange::Changed,
        }
    }
}

impl Source {
    fn open(root: &Path) -> Result<Self, String> {
        git::open_isolated(&repo::store_dir(root))
            .map(|store| Self { store })
            .map_err(read_error)
    }

    fn commit(&self, id: ObjectId) -> Result<gix::objs::Commit, String> {
        git::read_commit(&self.store, id).map_err(read_error)
    }

    fn parent(&self, id: ObjectId) -> Result<ObjectId, String> {
        self.commit(id)?
            .parents
            .first()
            .copied()
            .ok_or_else(|| read_error(GitError::NotFound))
    }

    fn sides(&self, from: ObjectId, to: ObjectId, path: &str) -> Result<Sides, String> {
        Ok(Sides {
            old: git::entry_at(&self.store, from, path).map_err(read_error)?,
            new: git::entry_at(&self.store, to, path).map_err(read_error)?,
        })
    }

    /// The content shown for an entry; empty for none.
    fn content(&self, entry: Option<(ObjectId, EntryKind)>) -> Result<Vec<u8>, String> {
        match entry {
            None => Ok(Vec::new()),
            Some((id, EntryKind::Commit)) => Ok(format!("Subproject commit {id}\n").into_bytes()),
            Some((id, _)) => git::read_blob(&self.store, id).map_err(read_error),
        }
    }

    fn paths(&self, from: ObjectId, to: ObjectId) -> Result<Vec<String>, String> {
        git::changed_paths(&self.store, from, to).map_err(read_error)
    }

    fn stats(&self, from: ObjectId, to: ObjectId) -> Result<Vec<FileStat>, String> {
        self.paths(from, to)?
            .into_iter()
            .map(|path| {
                let sides = self.sides(from, to, &path)?;
                let (old, new) = (self.content(sides.old)?, self.content(sides.new)?);
                let (removed, added, binary) =
                    match (std::str::from_utf8(&old), std::str::from_utf8(&new)) {
                        (Ok(a), Ok(b)) => {
                            let (removed, added) = lines_changed(a, b);
                            (removed.len() as u64, added.len() as u64, false)
                        }
                        _ => (0, 0, true),
                    };
                Ok(FileStat {
                    change: sides.change(),
                    path,
                    added,
                    removed,
                    binary,
                })
            })
            .collect()
    }

    /// The files that commits `a` and `b` do not change in the same way: the same kind of change and modes, and the
    /// same removed and added lines in the same order (a binary file: the same result). Line numbers and the
    /// surrounding lines do not count. A file only one of them changes is one.
    pub(super) fn differing(&self, a: ObjectId, b: ObjectId) -> Result<Vec<String>, String> {
        let (pa, pb) = (self.parent(a)?, self.parent(b)?);
        let in_a: BTreeSet<String> = self.paths(pa, a)?.into_iter().collect();
        let in_b: BTreeSet<String> = self.paths(pb, b)?.into_iter().collect();
        let mut differing = Vec::new();
        for path in in_a.union(&in_b) {
            if !(in_a.contains(path) && in_b.contains(path)) {
                differing.push(path.clone());
                continue;
            }
            let (x, y) = (self.sides(pa, a, path)?, self.sides(pb, b, path)?);
            let mode = |s: &Sides| (s.old.map(|e| e.1), s.new.map(|e| e.1));
            let (xo, xn) = (self.content(x.old)?, self.content(x.new)?);
            let (yo, yn) = (self.content(y.old)?, self.content(y.new)?);
            let text = |b| std::str::from_utf8(b).ok();
            let same = mode(&x) == mode(&y)
                && match (text(&xo), text(&xn), text(&yo), text(&yn)) {
                    (Some(xo), Some(xn), Some(yo), Some(yn)) => {
                        lines_changed(xo, xn) == lines_changed(yo, yn)
                    }
                    _ => x.new.map(|e| e.0) == y.new.map(|e| e.0),
                };
            if !same {
                differing.push(path.clone());
            }
        }
        Ok(differing)
    }

    /// What an update did to `change`, and the files that differ when it is [`Moved::Changed`].
    fn compare(&self, change: &Change) -> Result<(Moved, Vec<String>), String> {
        Ok(match &change.commit {
            None => (Moved::Dropped, Vec::new()),
            Some(c) if *c == change.approved => (Moved::No, Vec::new()),
            Some(c) => {
                let differing = self.differing(id_of(&change.approved)?, id_of(c)?)?;
                let moved = if differing.is_empty() {
                    Moved::Same
                } else {
                    Moved::Changed
                };
                (moved, differing)
            }
        })
    }

    /// The version's changes, oldest first: its record, or for a record without them the commits themselves.
    fn changes(&self, meta: &GenMeta) -> Result<Vec<Change>, String> {
        if !meta.changes.is_empty() {
            return Ok(meta.changes.clone());
        }
        // Newest first, down to the release; an unreadable commit is listed and ends the walk.
        let base = id_of(&meta.base_commit)?;
        let mut at = id_of(&meta.commit)?;
        let mut chain = Vec::new();
        while at != base && chain.len() < MAX_COMMITS {
            chain.push(at);
            match self.parent(at) {
                Ok(parent) => at = parent,
                Err(_) => break,
            }
        }
        Ok(chain
            .iter()
            .rev()
            .map(|id| Change {
                commit: Some(id.to_string()),
                approved: id.to_string(),
            })
            .collect())
    }

    /// The files a commit changes against its parent.
    fn commit_stats(&self, commit: &str) -> Result<Vec<FileStat>, String> {
        let id = id_of(commit)?;
        self.stats(self.parent(id)?, id)
    }

    /// What can be read of `change`; [`Moved::Unreadable`] when that is not all of it.
    fn change_detail(&self, change: Change) -> ChangeDetail {
        let shown = change.commit.as_ref().unwrap_or(&change.approved);
        let commit = id_of(shown).and_then(|id| self.commit(id));
        let (message, time_ms) = match &commit {
            Ok(c) => (
                String::from_utf8_lossy(&c.message).trim().to_string(),
                u64::try_from(c.author.time.seconds).unwrap_or(0) * 1000,
            ),
            Err(_) => (String::new(), 0),
        };
        let subject = match &commit {
            Ok(_) => message.lines().next().unwrap_or_default().to_string(),
            Err(_) => format!("Change {}", shown.chars().take(12).collect::<String>()),
        };
        let compared = self.compare(&change).and_then(|(moved, differing)| {
            let approved_files = if moved == Moved::Changed {
                self.commit_stats(&change.approved)?
            } else {
                Vec::new()
            };
            Ok((moved, approved_files, differing))
        });
        let files = self.commit_stats(shown);
        let (moved, approved_files, differing_files) = match (&files, compared) {
            (Ok(_), Ok(compared)) => compared,
            _ => (Moved::Unreadable, Vec::new(), Vec::new()),
        };
        ChangeDetail {
            subject,
            message,
            time_ms,
            commit: change.commit,
            approved: change.approved,
            moved,
            files: files.unwrap_or_default(),
            approved_files,
            differing_files,
        }
    }

    fn release(&self, base: ObjectId) -> String {
        let named = || -> Option<String> {
            let (id, _) = git::entry_at(&self.store, base, VERSION_FILE).ok()??;
            let text = String::from_utf8(git::read_blob(&self.store, id).ok()?).ok()?;
            let line = text
                .lines()
                .find_map(|l| l.trim().strip_prefix("versionName = \""))?;
            line.split_once('"').map(|(name, _)| name.to_string())
        };
        named().unwrap_or_else(|| base.to_string()[..12].to_string())
    }
}

/// The lines removed from `a` and added to make `b`, each with its line ending, in order.
fn lines_changed(a: &str, b: &str) -> (Vec<String>, Vec<String>) {
    let diff = similar::TextDiff::configure()
        .timeout(DIFF_TIMEOUT)
        .diff_lines(a, b);
    let (mut removed, mut added) = (Vec::new(), Vec::new());
    for change in diff.iter_all_changes() {
        match change.tag() {
            similar::ChangeTag::Delete => removed.push(change.value().to_string()),
            similar::ChangeTag::Insert => added.push(change.value().to_string()),
            similar::ChangeTag::Equal => {}
        }
    }
    (removed, added)
}

fn meta_of(root: &Path, id: u64) -> Result<GenMeta, String> {
    list_generations(root)
        .into_iter()
        .find(|g| g.id == id)
        .map(|g| g.meta)
        .ok_or_else(|| InstallError::Gone.to_string())
}

/// What version `id` changes.
pub fn detail(root: &Path, id: u64) -> Result<VersionDetail, String> {
    let meta = meta_of(root, id)?;
    let source = Source::open(root)?;
    let base = id_of(&meta.base_commit)?;
    let changes = source
        .changes(&meta)?
        .into_iter()
        .rev()
        .map(|c| source.change_detail(c))
        .collect();
    Ok(VersionDetail {
        release: source.release(base),
        changes,
        // Empty when unreadable: the change that cannot be read says so.
        files: source.stats(base, id_of(&meta.commit)?).unwrap_or_default(),
    })
}

/// The sides of the diff of the file `path` in version `id`: of `commit`, one of the version's changes' commits (held or
/// approved), or with `None` of the whole version against the shipped commit.
pub(crate) fn diff_sides(
    root: &Path,
    id: u64,
    commit: Option<&str>,
    path: &str,
) -> Result<DiffSides, String> {
    let meta = meta_of(root, id)?;
    let source = Source::open(root)?;
    let (from, to) = match commit {
        None => (id_of(&meta.base_commit)?, id_of(&meta.commit)?),
        Some(c) => {
            let known = source
                .changes(&meta)?
                .iter()
                .any(|change| change.approved == c || change.commit.as_deref() == Some(c));
            if !known {
                return Err("This version has no such change.".into());
            }
            let to = id_of(c)?;
            (source.parent(to)?, to)
        }
    };
    let changed: BTreeSet<String> = source.paths(from, to)?.into_iter().collect();
    if !changed.contains(path) {
        return Err("This change does not touch that file.".into());
    }
    let sides = source.sides(from, to, path)?;
    let file = |entry: Option<(ObjectId, EntryKind)>| -> Result<Files, String> {
        Ok(match entry {
            None => Files::new(),
            some => Files::from([(path.to_string(), source.content(some)?)]),
        })
    };
    Ok(DiffSides {
        note: sides.change().note(),
        old: file(sides.old)?,
        new: file(sides.new)?,
    })
}

/// The changes of a kept version that the user should look at after an update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToCheck {
    pub version: u64,
    /// Changes whose lines the update changed.
    pub changed: u64,
    /// Changes that cannot be read.
    pub unreadable: u64,
}

/// The kept version an update carried the changes into, whose newest commit is `tip`, and what of it to look at.
/// `None` when there is nothing, or no such version.
pub fn changed_in_update(root: &Path, tip: &str) -> Option<ToCheck> {
    let found = list_generations(root)
        .into_iter()
        .filter(|g| g.meta.commit == tip)
        .max_by_key(|g| g.id)?;
    let moved: Vec<Moved> = match Source::open(root) {
        Ok(source) => found
            .meta
            .changes
            .into_iter()
            .map(|c| source.change_detail(c).moved)
            .collect(),
        Err(_) => vec![Moved::Unreadable; found.meta.changes.len()],
    };
    let count = |of: Moved| moved.iter().filter(|m| **m == of).count() as u64;
    let to_check = ToCheck {
        version: found.id,
        changed: count(Moved::Changed),
        unreadable: count(Moved::Unreadable),
    };
    (to_check.changed + to_check.unreadable > 0).then_some(to_check)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jsbuild::overlay::Overlay;
    use crate::jsbuild::reconcile::test_git;
    use crate::jsbuild::GenerationStore;
    use crate::review::diff::Spool;

    const GRADLE: &str = "android {\n    versionName = \"2.4.0\"\n}\n";
    const A: &str = "one\ntwo\nthree\nfour\nfive\n";
    const A_EDIT: &str = "one\ntwo\nTHREE\nfour\nfive\n";

    struct Fixture {
        dir: tempfile::TempDir,
        store: GenerationStore,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let store = GenerationStore::open(dir.path()).unwrap();
            test_git::init(&repo::store_dir(dir.path()));
            Self { dir, store }
        }

        fn commit(&self, parent: Option<&str>, files: &[(&str, &str)], message: &str) -> String {
            let parents: Vec<&str> = parent.into_iter().collect();
            test_git::commit(
                &repo::store_dir(self.dir.path()),
                &parents,
                files.iter().map(|(p, t)| (*p, t.as_bytes())),
                message,
            )
        }

        fn install(&self, base: &str, tip: &str, changes: &[(Option<&str>, &str)]) -> u64 {
            let meta = GenMeta {
                base_commit: base.into(),
                commit: tip.into(),
                interface: 1,
                created_ms: 1,
                smoke: Default::default(),
                snapshot_digest: "d".into(),
                description: "d".into(),
                changes: changes
                    .iter()
                    .map(|(c, a)| Change {
                        commit: c.map(str::to_string),
                        approved: a.to_string(),
                    })
                    .collect(),
            };
            self.store.install(&Overlay::default(), meta).unwrap()
        }

        fn detail(&self, id: u64) -> VersionDetail {
            detail(self.dir.path(), id).unwrap()
        }
    }

    const SRC: &str = "runtime-js/src/a.ts";

    fn found(version: u64, changed: u64, unreadable: u64) -> ToCheck {
        ToCheck {
            version,
            changed,
            unreadable,
        }
    }

    /// The rows of the paged diff of one file, each long line put together again.
    fn diff_of(
        root: &Path,
        id: u64,
        commit: Option<&str>,
        path: &str,
    ) -> Result<Vec<String>, String> {
        let sides = diff_sides(root, id, commit, path)?;
        let dir = tempfile::tempdir().unwrap();
        let spool = Spool::open(dir.path(), sides.note, &sides.old, &sides.new, u64::MAX).unwrap();
        let mut lines: Vec<String> = Vec::new();
        for n in 0..spool.summary().chunks {
            for row in spool.chunk(n).unwrap() {
                match lines.last_mut() {
                    Some(line) if row.continued => line.push_str(&row.text),
                    _ => lines.push(row.text),
                }
            }
        }
        Ok(lines)
    }

    #[test]
    fn a_version_lists_its_changes_newest_first_with_their_files() {
        let f = Fixture::new();
        let gradle = (VERSION_FILE, GRADLE);
        let base = f.commit(None, &[gradle, (SRC, A)], "PiDroid");
        let one = f.commit(Some(&base), &[gradle, (SRC, A_EDIT)], "Shout\n\nThree.");
        let two = f.commit(
            Some(&one),
            &[gradle, (SRC, A_EDIT), ("README.md", "hi\n")],
            "Add a readme",
        );
        let id = f.install(&base, &two, &[]);
        let d = f.detail(id);
        assert_eq!(d.release, "2.4.0");
        let subjects: Vec<_> = d.changes.iter().map(|c| c.subject.as_str()).collect();
        assert_eq!(subjects, ["Add a readme", "Shout"]);
        assert_eq!(d.changes[1].message, "Shout\n\nThree.");
        assert_eq!(d.changes[1].moved, Moved::No);
        assert_eq!(d.changes[1].time_ms, 1_767_225_600_000);
        assert_eq!(
            d.changes[1].files,
            [FileStat {
                path: SRC.into(),
                change: FileChange::Changed,
                added: 1,
                removed: 1,
                binary: false,
            }]
        );
        assert_eq!(d.changes[0].files[0].change, FileChange::Added);
        let all: Vec<_> = d.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(all, ["README.md", SRC]);
    }

    /// A change approved on one release and carried to another, where the carried commit holds `now`.
    fn carried(now: &str) -> (Fixture, u64, String, String) {
        let f = Fixture::new();
        let old = f.commit(None, &[(SRC, A)], "PiDroid 1");
        let approved = f.commit(Some(&old), &[(SRC, A_EDIT)], "Shout");
        let new_text = format!("zero\n{A}");
        let new = f.commit(None, &[(SRC, &new_text)], "PiDroid 2");
        let held = f.commit(Some(&new), &[(SRC, now)], "Shout");
        let id = f.install(&new, &held, &[(Some(&held), &approved)]);
        (f, id, approved, held)
    }

    #[test]
    fn lines_moved_elsewhere_in_the_file_are_the_same_change() {
        let (f, id, _, held) = carried(&format!("zero\n{A_EDIT}"));
        let change = &f.detail(id).changes[0];
        assert_eq!(change.moved, Moved::Same);
        assert!(change.approved_files.is_empty());
        assert!(change.differing_files.is_empty());
        assert_eq!(changed_in_update(f.dir.path(), &held), None);
    }

    #[test]
    fn a_different_added_line_or_whitespace_is_a_changed_change() {
        for now in [
            "zero\none\ntwo\nTHREE!\nfour\nfive\n",
            "zero\none\ntwo\n THREE\nfour\nfive\n",
        ] {
            let (f, id, approved, held) = carried(now);
            let change = &f.detail(id).changes[0];
            assert_eq!(change.moved, Moved::Changed);
            assert_eq!(change.approved_files.len(), 1);
            assert_eq!(change.differing_files, [SRC]);
            assert_eq!(
                changed_in_update(f.dir.path(), &held),
                Some(found(id, 1, 0))
            );
            let text = |c: &str| diff_of(f.dir.path(), id, Some(c), SRC).unwrap();
            assert!(text(&approved).contains(&"+THREE".to_string()));
            assert!(!text(&held).contains(&"+THREE".to_string()));
        }
    }

    #[test]
    fn only_the_files_that_differ_are_named() {
        let f = Fixture::new();
        let old = f.commit(None, &[("a", A), ("b", A)], "PiDroid 1");
        let approved = f.commit(Some(&old), &[("a", A_EDIT), ("b", A_EDIT)], "Shout");
        let new = f.commit(None, &[("a", A), ("b", A), ("c", "c\n")], "PiDroid 2");
        let held = f.commit(
            Some(&new),
            &[("a", A_EDIT), ("b", "two\n"), ("c", "C\n")],
            "Shout",
        );
        let id = f.install(&new, &held, &[(Some(&held), &approved)]);
        assert_eq!(f.detail(id).changes[0].differing_files, ["b", "c"]);
    }

    #[test]
    fn a_dropped_change_is_listed_from_what_was_approved() {
        let f = Fixture::new();
        let base = f.commit(None, &[(SRC, A)], "PiDroid 1");
        let approved = f.commit(Some(&base), &[(SRC, A_EDIT)], "Shout");
        let new = f.commit(None, &[(SRC, A_EDIT)], "PiDroid 2");
        let id = f.install(&new, &new, &[(None, &approved)]);
        let d = f.detail(id);
        assert_eq!(d.changes[0].moved, Moved::Dropped);
        assert_eq!(d.changes[0].files.len(), 1);
        assert!(d.files.is_empty());
        // No version name to read: the commit.
        assert_eq!(d.release, new[..12]);
    }

    #[test]
    fn a_diff_is_read_only_for_a_file_and_a_change_of_the_version() {
        let f = Fixture::new();
        let base = f.commit(None, &[(SRC, A), ("b", "b\n")], "PiDroid");
        let one = f.commit(Some(&base), &[(SRC, A_EDIT)], "Shout and drop b");
        let id = f.install(&base, &one, &[]);
        let root = f.dir.path();
        let whole = diff_of(root, id, None, "b").unwrap();
        assert!(whole.contains(&"-b".to_string()));
        assert!(diff_of(root, id, None, "c").is_err());
        assert!(diff_of(root, id, Some(&base), "b").is_err());
        assert!(diff_of(root, id + 1, None, "b").is_err());
    }

    #[test]
    fn a_diff_holds_one_file_and_every_line_of_it() {
        let f = Fixture::new();
        let base = f.commit(None, &[("x", ""), ("other", "a\n")], "PiDroid");
        let long = "y".repeat(1 << 20);
        let many: String = (0..5_000).map(|i| format!("line {i}\n")).collect();
        let text = format!("{long}\n{many}after\n");
        let repo_dir = repo::store_dir(f.dir.path());
        let one = test_git::commit(
            &repo_dir,
            &[&base],
            [
                ("x", text.as_bytes()),
                ("other", b"b\n"),
                ("bin", &[0xff, 0x00][..]),
            ],
            "all",
        );
        let id = f.install(&base, &one, &[]);
        assert!(f.detail(id).files.iter().any(|f| f.binary));
        let got = diff_of(f.dir.path(), id, None, "x").unwrap();
        let added: Vec<&str> = got
            .iter()
            .filter(|l| l.starts_with('+') && !l.starts_with("+++"))
            .map(|l| &l[1..])
            .collect();
        assert_eq!(added, text.lines().collect::<Vec<_>>());
        assert!(!got.iter().any(|l| l == "+b"), "another file's line");
        assert_eq!(
            diff_of(f.dir.path(), id, None, "bin").unwrap(),
            ["Binary file bin, 2 bytes"]
        );
    }

    /// A commit on `parent` that holds `path` as `mode`, with the content it has there.
    fn with_mode(f: &Fixture, parent: &str, path: &str, mode: &str) -> String {
        let git_dir = repo::store_dir(f.dir.path()).join(".git");
        let index = f.dir.path().join("mode-index");
        let env = [
            ("GIT_DIR", git_dir.as_path()),
            ("GIT_INDEX_FILE", index.as_path()),
        ];
        let run = |args: &[&str]| test_git::run(f.dir.path(), args, &env);
        run(&["read-tree", parent]);
        let blob = run(&["rev-parse", &format!("{parent}:{path}")]);
        run(&[
            "update-index",
            "--cacheinfo",
            &format!("{mode},{blob},{path}"),
        ]);
        let tree = run(&["write-tree"]);
        run(&["commit-tree", &tree, "-p", parent, "-m", "mode"])
    }

    #[test]
    fn a_change_of_mode_alone_says_what_the_file_became() {
        let f = Fixture::new();
        let base = f.commit(None, &[(SRC, A)], "PiDroid");
        let exec = with_mode(&f, &base, SRC, "100755");
        let plain = with_mode(&f, &exec, SRC, "100644");
        let link = with_mode(&f, &plain, SRC, "120000");
        let file = with_mode(&f, &link, SRC, "100644");
        for (from, to, change, line) in [
            (
                &base,
                &exec,
                FileChange::Executable,
                "This file is now executable.",
            ),
            (
                &exec,
                &plain,
                FileChange::NotExecutable,
                "This file is no longer executable.",
            ),
            (
                &plain,
                &link,
                FileChange::Symlink,
                "This file is now a symbolic link.",
            ),
            (
                &link,
                &file,
                FileChange::File,
                "This file is now a regular file.",
            ),
        ] {
            let id = f.install(from, to, &[]);
            assert_eq!(f.detail(id).files[0].change, change);
            assert_eq!(diff_of(f.dir.path(), id, None, SRC).unwrap(), [line]);
        }
    }

    const MISSING: &str = "0123456789012345678901234567890123456789";

    #[test]
    fn an_unreadable_change_leaves_the_others_and_is_counted() {
        let f = Fixture::new();
        let base = f.commit(None, &[(SRC, A)], "PiDroid");
        let one = f.commit(Some(&base), &[(SRC, A_EDIT)], "Shout");
        let id = f.install(
            &base,
            &one,
            &[(Some(MISSING), MISSING), (Some(&one), MISSING)],
        );
        let d = f.detail(id);
        // The held commit is readable, what was approved is not: what can be read is shown.
        assert_eq!(d.changes[0].moved, Moved::Unreadable);
        assert_eq!(d.changes[0].subject, "Shout");
        assert_eq!(d.changes[0].files.len(), 1);
        assert_eq!(d.changes[1].moved, Moved::Unreadable);
        assert!(d.changes[1].files.is_empty());
        assert_eq!(d.files.len(), 1);
        assert_eq!(changed_in_update(f.dir.path(), &one), Some(found(id, 0, 2)));
    }

    #[test]
    fn the_release_is_read_from_the_apps_own_gradle_file() {
        let gradle = include_str!("../../../../ui/android/app/build.gradle.kts");
        let f = Fixture::new();
        let base = f.commit(None, &[(VERSION_FILE, gradle)], "PiDroid");
        let release = Source::open(f.dir.path())
            .unwrap()
            .release(id_of(&base).unwrap());
        // A version name, not the short commit id that stands in when none is found.
        assert_eq!(release.split('.').count(), 3, "{release}");
        assert!(
            release.split('.').all(|n| n.parse::<u32>().is_ok()),
            "{release}"
        );
    }

    #[test]
    fn a_version_without_a_record_lists_what_it_can_read() {
        let f = Fixture::new();
        let base = f.commit(None, &[(SRC, A)], "PiDroid");
        let one = f.commit(Some(&base), &[(SRC, A_EDIT)], "one");
        let two = f.commit(Some(&one), &[(SRC, "two\n")], "two");
        let three = f.commit(Some(&two), &[(SRC, "three\n")], "three");
        let id = f.install(&base, &three, &[]);
        let objects = repo::store_dir(f.dir.path()).join(".git/objects");
        std::fs::remove_file(objects.join(&one[..2]).join(&one[2..])).unwrap();
        let d = f.detail(id);
        let moved: Vec<_> = d.changes.iter().map(|c| c.moved).collect();
        assert_eq!(moved, [Moved::No, Moved::Unreadable, Moved::Unreadable]);
        assert_eq!(d.changes[0].subject, "three");
    }
}
