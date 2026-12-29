//! What a kept version of PiDroid's own code changes: its changes and their diffs, read from Rust's source store and
//! the version's record alone. Design: `docs/superpowers/specs/2026-12-29-own-code-changes-and-pull-requests-design.md`
//! sections 3 and 4.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use gix::objs::tree::EntryKind;
use gix::ObjectId;

use super::card::{diff_lines, DiffLine};
use super::generations::{Change, GenMeta};
use super::git::{self, GitError};
use super::reconcile::MAX_COMMITS;
use super::{list_generations, repo};
use crate::ext::proposal::diff_detail;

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
}

/// What happened to a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileChange {
    Added,
    Changed,
    Deleted,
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

/// One file's diff.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDiff {
    pub lines: Vec<DiffLine>,
    /// Lines left out past the card's caps; a line of `lines` stands where they were, unless they were at the end.
    pub left_out: u64,
}

const GONE: &str = "That version is gone.";

fn read_error(e: GitError) -> String {
    format!("PiDroid could not read this version's source: {e}")
}

fn id_of(hex: &str) -> Result<ObjectId, String> {
    ObjectId::from_hex(hex.as_bytes())
        .map_err(|_| "This version's record does not name a commit.".into())
}

struct Source {
    store: gix::Repository,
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

    /// Whether commits `a` and `b` change the same files in the same way: the same kinds of change and modes, and per
    /// file the same removed and added lines in the same order (a binary file: the same result). Line numbers and the
    /// surrounding lines do not count.
    fn same_lines(&self, a: ObjectId, b: ObjectId) -> Result<bool, String> {
        let (pa, pb) = (self.parent(a)?, self.parent(b)?);
        let paths = self.paths(pa, a)?;
        if paths != self.paths(pb, b)? {
            return Ok(false);
        }
        for path in &paths {
            let (x, y) = (self.sides(pa, a, path)?, self.sides(pb, b, path)?);
            let mode = |s: &Sides| (s.old.map(|e| e.1), s.new.map(|e| e.1));
            if mode(&x) != mode(&y) {
                return Ok(false);
            }
            let (xo, xn) = (self.content(x.old)?, self.content(x.new)?);
            let (yo, yn) = (self.content(y.old)?, self.content(y.new)?);
            let text = |b| std::str::from_utf8(b).ok();
            let same = match (text(&xo), text(&xn), text(&yo), text(&yn)) {
                (Some(xo), Some(xn), Some(yo), Some(yn)) => {
                    lines_changed(xo, xn) == lines_changed(yo, yn)
                }
                _ => x.new.map(|e| e.0) == y.new.map(|e| e.0),
            };
            if !same {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn moved(&self, change: &Change) -> Result<Moved, String> {
        Ok(match &change.commit {
            None => Moved::Dropped,
            Some(c) if *c == change.approved => Moved::No,
            Some(c) => {
                if self.same_lines(id_of(&change.approved)?, id_of(c)?)? {
                    Moved::Same
                } else {
                    Moved::Changed
                }
            }
        })
    }

    /// The version's changes, oldest first: its record, or for a record without them the commits themselves.
    fn changes(&self, meta: &GenMeta) -> Result<Vec<Change>, String> {
        if !meta.changes.is_empty() {
            return Ok(meta.changes.clone());
        }
        let chain = git::first_parent_chain(
            &self.store,
            id_of(&meta.base_commit)?,
            id_of(&meta.commit)?,
            MAX_COMMITS,
        )
        .map_err(read_error)?;
        Ok(chain
            .iter()
            .map(|id| Change {
                commit: Some(id.to_string()),
                approved: id.to_string(),
            })
            .collect())
    }

    fn change_detail(&self, change: Change) -> Result<ChangeDetail, String> {
        let moved = self.moved(&change)?;
        let shown = id_of(change.commit.as_ref().unwrap_or(&change.approved))?;
        let commit = self.commit(shown)?;
        let message = String::from_utf8_lossy(&commit.message).trim().to_string();
        let files = self.stats(self.parent(shown)?, shown)?;
        let approved_files = if moved == Moved::Changed {
            let approved = id_of(&change.approved)?;
            self.stats(self.parent(approved)?, approved)?
        } else {
            Vec::new()
        };
        Ok(ChangeDetail {
            subject: message.lines().next().unwrap_or_default().to_string(),
            message,
            time_ms: u64::try_from(commit.author.time.seconds).unwrap_or(0) * 1000,
            commit: change.commit,
            approved: change.approved,
            moved,
            files,
            approved_files,
        })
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
        .ok_or_else(|| GONE.into())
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
        .collect::<Result<_, _>>()?;
    Ok(VersionDetail {
        release: source.release(base),
        changes,
        files: source.stats(base, id_of(&meta.commit)?)?,
    })
}

/// The diff of the file `path` in version `id`: of `commit`, one of the version's changes' commits (held or approved),
/// or with `None` of the whole version against the shipped commit.
pub fn file_diff(
    root: &Path,
    id: u64,
    commit: Option<&str>,
    path: &str,
) -> Result<FileDiff, String> {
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
    let file = |entry: Option<(ObjectId, EntryKind)>| -> Result<BTreeMap<String, Vec<u8>>, String> {
        Ok(match entry {
            None => BTreeMap::new(),
            some => BTreeMap::from([(path.to_string(), source.content(some)?)]),
        })
    };
    let shown = diff_detail(&file(sides.old)?, &file(sides.new)?);
    let mut lines: Vec<&str> = shown.text.lines().collect();
    // `diff_detail`'s `… N more lines` ends its text when the last lines are left out; `left_out` says it.
    if lines
        .last()
        .is_some_and(|l| l.starts_with("… ") && l.ends_with(" more lines"))
    {
        lines.pop();
    }
    Ok(FileDiff {
        lines: diff_lines(&lines),
        left_out: shown.more,
    })
}

/// The kept version an update carried the changes into, whose newest commit is `tip`, and how many of its changes the
/// update changed. `None` when it changed none, or the version cannot be read.
pub fn changed_in_update(root: &Path, tip: &str) -> Option<(u64, u64)> {
    let found = list_generations(root)
        .into_iter()
        .filter(|g| g.meta.commit == tip)
        .max_by_key(|g| g.id)?;
    let source = Source::open(root).ok()?;
    let changed = found
        .meta
        .changes
        .iter()
        .filter(|c| matches!(source.moved(c), Ok(Moved::Changed)))
        .count() as u64;
    (changed > 0).then_some((found.id, changed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ext::proposal::MAX_DIFF_BYTES;
    use crate::jsbuild::overlay::Overlay;
    use crate::jsbuild::reconcile::test_git;
    use crate::jsbuild::GenerationStore;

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
            assert_eq!(changed_in_update(f.dir.path(), &held), Some((id, 1)));
            let text = |c: &str| {
                file_diff(f.dir.path(), id, Some(c), SRC)
                    .unwrap()
                    .lines
                    .into_iter()
                    .map(|l| l.text)
                    .collect::<Vec<_>>()
            };
            assert!(text(&approved).contains(&"+THREE".to_string()));
            assert!(!text(&held).contains(&"+THREE".to_string()));
        }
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
        let whole = file_diff(root, id, None, "b").unwrap();
        assert!(whole.lines.iter().any(|l| l.text == "-b"));
        assert_eq!(whole.left_out, 0);
        assert!(file_diff(root, id, None, "c").is_err());
        assert!(file_diff(root, id, Some(&base), "b").is_err());
        assert!(file_diff(root, id + 1, None, "b").is_err());
    }

    #[test]
    fn a_binary_file_and_an_oversized_line_say_what_is_not_shown() {
        let f = Fixture::new();
        let base = f.commit(None, &[("x", "")], "PiDroid");
        let long = format!("{}\nafter\n", "y".repeat(MAX_DIFF_BYTES));
        let repo_dir = repo::store_dir(f.dir.path());
        let one = test_git::commit(
            &repo_dir,
            &[&base],
            [("x", long.as_bytes()), ("bin", &[0xff, 0x00][..])],
            "both",
        );
        let id = f.install(&base, &one, &[]);
        let d = f.detail(id);
        assert!(d.files[0].binary);
        let x = file_diff(f.dir.path(), id, None, "x").unwrap();
        assert_eq!(x.left_out, 1);
        // The lines after the gap stay, the last one too.
        assert_eq!(x.lines.last().unwrap().text, "+after");
        assert_eq!(
            file_diff(f.dir.path(), id, None, "bin")
                .unwrap()
                .lines
                .len(),
            1
        );
    }
}
