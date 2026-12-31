//! A version's commits carried onto a fetched upstream tip, to be sent as a pull request. Design:
//! `docs/superpowers/specs/2026-12-29-own-code-changes-and-pull-requests-design.md` section 5.4.
//!
//! The fetched repository is untrusted. The picks run in a scratch repository, so neither Rust's source store nor the
//! fetched repository grows until [`write_branch`] adds the result to the latter.

use std::path::Path;

use gix::prelude::Write as _;
use gix::ObjectId;

use super::git::{self, GitError, ImportCaps};
use super::history::Source;
use super::proposal::first_line;
use super::reconcile::{pick_chain, PickStop, Picks, MAX_COMMITS};
use super::repo;

/// A version's commits on the fetched tip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rebased {
    /// The new commits, parents first.
    pub commits: Vec<ObjectId>,
    /// Commits of the version whose changes upstream already has.
    pub dropped: Vec<ObjectId>,
    /// The fetched tip they sit on.
    pub onto: ObjectId,
}

/// What [`rebase`] came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rebase {
    /// Every change is carried over with the same lines added and removed.
    Same(Rebased),
    /// Lines differ, or some changes are already upstream.
    Changed(Rebased),
    AlreadyUpstream,
    /// `commit` of the version clashes in `paths`, or is a merge commit.
    Conflict {
        commit: ObjectId,
        /// The first line of its message. Untrusted text.
        subject: String,
        paths: Vec<String>,
    },
}

const OURS: &str = "PiDroid could not read this version's source";
const THEIRS: &str = "PiDroid could not read the latest PiDroid source it downloaded";
const PICK: &str = "PiDroid could not put your change on the latest PiDroid";
const WRITE: &str = "PiDroid could not prepare the branch to send";

fn failed<E: std::fmt::Display>(what: &str) -> impl Fn(E) -> String + '_ {
    move |e| format!("{what}: {e}")
}

/// Copies what `into` lacks of `commits` (their trees and blobs, not their parents) from `from`, as loose objects.
fn copy(
    from: &gix::Repository,
    into: &gix::Repository,
    commits: &[ObjectId],
) -> Result<(), GitError> {
    let has = |id: ObjectId| into.has_object(id);
    for (_, kind, data) in git::missing_objects(from, &has, commits, ImportCaps::default())? {
        into.write_buf(kind, &data)
            .map_err(|e| GitError::Git(e.to_string()))?;
    }
    Ok(())
}

/// The conflict of `commit`: its first line, and `paths` or, when none are given, the files it changes against its
/// first parent.
fn conflict(
    store: &gix::Repository,
    commit: ObjectId,
    paths: Option<Vec<String>>,
) -> Result<Rebase, String> {
    let read = git::read_commit(store, commit).map_err(failed(OURS))?;
    let paths = match (paths, read.parents.first()) {
        (Some(p), _) => p,
        (None, Some(parent)) => git::changed_paths(store, *parent, commit).map_err(failed(OURS))?,
        (None, None) => Vec::new(),
    };
    Ok(Rebase::Conflict {
        commit,
        subject: first_line(&read.message),
        paths,
    })
}

/// Cherry-picks the commits after `base` up to `tip` of `store` (Rust's source store) onto `refs/remotes/origin/main`
/// of `fetched` (the bare repository a publisher fetched into). `scratch` is an empty folder, which holds the new
/// commits afterwards. Writes no object to `store` or `fetched`.
pub fn rebase(
    store: &Path,
    base: &str,
    tip: &str,
    fetched: &Path,
    scratch: &Path,
) -> Result<Rebase, String> {
    let id = |hex: &str, what: &str| ObjectId::from_hex(hex.as_bytes()).map_err(failed(what));
    let (base, tip) = (id(base, OURS)?, id(tip, OURS)?);
    repo::own_store(fetched).map_err(failed(THEIRS))?;
    let theirs = git::open_isolated(fetched).map_err(failed(THEIRS))?;
    let onto = repo::ref_value(fetched, &["remotes", "origin"], "main")
        .ok_or_else(|| format!("{THEIRS}: the download did not finish"))?;
    let onto = id(&onto, THEIRS)?;
    let store = git::open_isolated(store).map_err(failed(OURS))?;
    let chain = match git::first_parent_chain(&store, base, tip, MAX_COMMITS) {
        Ok(c) => c,
        Err(GitError::MergeCommit(merge)) => return conflict(&store, merge, None),
        Err(e) => return Err(failed(OURS)(e)),
    };
    repo::skeleton(scratch, true).map_err(failed(PICK))?;
    let work = git::open_isolated(scratch).map_err(failed(PICK))?;
    let mut ours = vec![base];
    ours.extend_from_slice(&chain);
    copy(&store, &work, &ours).map_err(failed(OURS))?;
    copy(&theirs, &work, &[onto]).map_err(failed(THEIRS))?;
    let Picks { commits, picks } = match pick_chain(&work, &chain, onto) {
        Ok(p) => p,
        Err(PickStop::Conflict { commit, paths }) => return conflict(&work, commit, Some(paths)),
        Err(PickStop::Merge(merge)) => return conflict(&work, merge, None),
        Err(PickStop::Git(e)) => return Err(failed(PICK)(e)),
    };
    if commits.is_empty() {
        return Ok(Rebase::AlreadyUpstream);
    }
    let dropped: Vec<ObjectId> = picks
        .iter()
        .filter_map(|(from, to)| to.is_none().then_some(*from))
        .collect();
    let source = Source { store: work };
    let mut same = dropped.is_empty();
    for (from, to) in picks {
        if let Some(to) = to {
            same = same && source.differing(from, to)?.is_empty();
        }
    }
    let rebased = Rebased {
        commits,
        dropped,
        onto,
    };
    Ok(if same {
        Rebase::Same(rebased)
    } else {
        Rebase::Changed(rebased)
    })
}

/// Writes `rebased`, read from the `scratch` repository [`rebase`] made it in, and `refs/heads/<branch>` at its last
/// commit into `fetched`. Only plain files go into real directories, and nothing is overwritten.
pub fn write_branch(
    fetched: &Path,
    scratch: &Path,
    rebased: &Rebased,
    branch: &str,
) -> Result<(), String> {
    let refused = || format!("{WRITE}: \"{branch}\" cannot be used as a branch name");
    gix::refs::FullName::try_from(format!("refs/heads/{branch}")).map_err(|_| refused())?;
    let tip = *rebased
        .commits
        .last()
        .ok_or_else(|| format!("{WRITE}: there is nothing to send"))?;
    let theirs = git::open_isolated(fetched).map_err(failed(THEIRS))?;
    let work = git::open_isolated(scratch).map_err(failed(WRITE))?;
    let has = |id: ObjectId| theirs.has_object(id);
    let missing = git::missing_objects(&work, &has, &rebased.commits, ImportCaps::default())
        .map_err(failed(WRITE))?;
    let odd = || format!("{WRITE}: the downloaded repository is not one PiDroid can add to");
    for (id, kind, data) in missing {
        if !repo::add_loose_object(fetched, id, kind, &data).map_err(failed(WRITE))? {
            return Err(odd());
        }
    }
    let mut parts: Vec<&str> = branch.split('/').collect();
    let name = parts.pop().ok_or_else(refused)?;
    parts.insert(0, "heads");
    let mut at = fetched.join("refs");
    if !repo::is_real_dir(&at) {
        return Err(odd());
    }
    for part in &parts {
        at.push(part);
        if !repo::ensure_real_dir(&at).map_err(failed(WRITE))? {
            return Err(odd());
        }
    }
    let written = repo::add_ref(fetched, &parts, name, tip).map_err(failed(WRITE))?;
    if !written && repo::ref_value(fetched, &parts, name) != Some(tip.to_string()) {
        return Err(format!("{WRITE}: the branch \"{branch}\" already exists"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::jsbuild::reconcile::test_git;

    const BASE: [(&str, &str); 2] = [
        (
            "a.ts",
            "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\n",
        ),
        ("b.ts", "bee\n"),
    ];

    fn git(dir: &Path, args: &[&str]) -> String {
        test_git::run(dir, args, &[])
    }

    fn write(dir: &Path, path: &str, text: &str) {
        let at = dir.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }

    fn commit(dir: &Path, files: &[(&str, &str)], message: &str) -> String {
        for (path, text) in files {
            write(dir, path, text);
        }
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-q", "-m", message]);
        git(dir, &["rev-parse", "HEAD"])
    }

    /// `a.ts` as the base has it, with `line` replaced by `text`.
    fn edited(line: &str, text: &str) -> String {
        BASE[0]
            .1
            .replace(&format!("{line}\n"), &format!("{text}\n"))
    }

    struct Fixture {
        dir: tempfile::TempDir,
        store: PathBuf,
        upstream: PathBuf,
        base: String,
    }

    /// A source store holding the base, and an upstream that starts at it.
    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let (store, upstream) = (dir.path().join("store"), dir.path().join("upstream"));
        test_git::init(&store);
        let base = commit(&store, &BASE, "base");
        git(
            dir.path(),
            &["clone", "-q", &store.to_string_lossy(), "upstream"],
        );
        Fixture {
            dir,
            store,
            upstream,
            base,
        }
    }

    impl Fixture {
        /// What a publisher leaves: a shallow bare clone of upstream with its tip at `origin/main`.
        fn fetch(&self) -> PathBuf {
            let url = format!("file://{}", self.upstream.display());
            git(
                self.dir.path(),
                &["clone", "-q", "--bare", "--depth", "1", &url, "fetched"],
            );
            let fetched = self.dir.path().join("fetched");
            git(
                &fetched,
                &["update-ref", "refs/remotes/origin/main", "HEAD"],
            );
            fetched
        }

        fn scratch(&self) -> PathBuf {
            let at = self.dir.path().join("scratch");
            std::fs::create_dir_all(&at).unwrap();
            at
        }

        fn rebase(&self, tip: &str, fetched: &Path) -> Result<Rebase, String> {
            rebase(&self.store, &self.base, tip, fetched, &self.scratch())
        }

        fn upstream_tip(&self) -> String {
            git(&self.upstream, &["rev-parse", "HEAD"])
        }
    }

    fn id(hex: &str) -> ObjectId {
        ObjectId::from_hex(hex.as_bytes()).unwrap()
    }

    #[test]
    fn same_lines_are_reported_as_same() {
        let f = fixture();
        let tip = commit(&f.store, &[("a.ts", &edited("two", "TWO"))], "mine");
        for n in 0..20 {
            commit(&f.upstream, &[("n.txt", &format!("{n}\n"))], "more");
        }
        commit(&f.upstream, &[("a.ts", &edited("nine", "NINE"))], "theirs");
        let fetched = f.fetch();
        let Ok(Rebase::Same(r)) = f.rebase(&tip, &fetched) else {
            panic!("not the same");
        };
        assert_eq!(r.commits.len(), 1);
        assert!(r.dropped.is_empty());
        assert_eq!(r.onto, id(&f.upstream_tip()));
        let parent = format!("{}^", r.commits[0]);
        assert_eq!(git(&f.scratch(), &["rev-parse", &parent]), f.upstream_tip());
    }

    #[test]
    fn files_outside_the_source_are_carried() {
        let f = fixture();
        let tip = commit(&f.store, &[(".tickets/x.md", "a ticket\n")], "mine");
        commit(&f.upstream, &[("b.ts", "bee!\n")], "theirs");
        let fetched = f.fetch();
        let Ok(Rebase::Same(r)) = f.rebase(&tip, &fetched) else {
            panic!("not the same");
        };
        let at = format!("{}:.tickets/x.md", r.commits[0]);
        assert_eq!(git(&f.scratch(), &["show", &at]), "a ticket");
    }

    #[test]
    fn a_partly_upstreamed_commit_is_changed() {
        let f = fixture();
        let mine = edited("two", "TWO").replace("nine\n", "NINE\n");
        let tip = commit(&f.store, &[("a.ts", &mine)], "mine");
        commit(&f.upstream, &[("a.ts", &edited("two", "TWO"))], "theirs");
        let fetched = f.fetch();
        assert!(matches!(f.rebase(&tip, &fetched), Ok(Rebase::Changed(_))));
    }

    #[test]
    fn a_dropped_commit_is_changed() {
        let f = fixture();
        let first = commit(&f.store, &[("b.ts", "bee!\n")], "first");
        let tip = commit(&f.store, &[("a.ts", &edited("two", "TWO"))], "second");
        commit(&f.upstream, &[("b.ts", "bee!\n")], "theirs");
        let fetched = f.fetch();
        let Ok(Rebase::Changed(r)) = f.rebase(&tip, &fetched) else {
            panic!("not changed");
        };
        assert_eq!(r.dropped, [id(&first)]);
        assert_eq!(r.commits.len(), 1);
    }

    #[test]
    fn everything_upstream_already() {
        let f = fixture();
        let tip = commit(&f.store, &[("b.ts", "bee!\n")], "mine");
        commit(&f.upstream, &[("b.ts", "bee!\n")], "theirs");
        let fetched = f.fetch();
        assert!(matches!(
            f.rebase(&tip, &fetched),
            Ok(Rebase::AlreadyUpstream)
        ));
    }

    #[test]
    fn a_clash_names_the_files() {
        let f = fixture();
        let tip = commit(&f.store, &[("a.ts", &edited("two", "mine"))], "my change");
        commit(&f.upstream, &[("a.ts", &edited("two", "theirs"))], "theirs");
        let fetched = f.fetch();
        let Ok(Rebase::Conflict {
            commit,
            subject,
            paths,
        }) = f.rebase(&tip, &fetched)
        else {
            panic!("no conflict");
        };
        assert_eq!(commit, id(&tip));
        assert_eq!(subject, "my change");
        assert_eq!(paths, ["a.ts"]);
    }

    #[test]
    fn a_merge_commit_is_refused() {
        let f = fixture();
        git(&f.store, &["checkout", "-q", "-b", "side"]);
        commit(&f.store, &[("s.ts", "side\n")], "side");
        git(&f.store, &["checkout", "-q", "main"]);
        commit(&f.store, &[("b.ts", "bee!\n")], "mine");
        git(
            &f.store,
            &["merge", "-q", "--no-ff", "-m", "merged", "side"],
        );
        let tip = git(&f.store, &["rev-parse", "HEAD"]);
        let fetched = f.fetch();
        let Ok(Rebase::Conflict { commit, .. }) = f.rebase(&tip, &fetched) else {
            panic!("no conflict");
        };
        assert_eq!(commit, id(&tip));
    }

    #[test]
    fn no_fetched_tip_is_an_error() {
        let f = fixture();
        let tip = commit(&f.store, &[("b.ts", "bee!\n")], "mine");
        let fetched = f.fetch();
        git(&fetched, &["update-ref", "-d", "refs/remotes/origin/main"]);
        assert!(f.rebase(&tip, &fetched).is_err());
    }

    #[test]
    fn a_fetch_missing_an_object_is_an_error() {
        let f = fixture();
        let tip = commit(&f.store, &[("b.ts", "bee!\n")], "mine");
        let fetched = f.fetch();
        // A ref to a commit that never arrived.
        std::fs::create_dir_all(fetched.join("refs/remotes/origin")).unwrap();
        std::fs::write(
            fetched.join("refs/remotes/origin/main"),
            format!("{}\n", "1".repeat(40)),
        )
        .unwrap();
        assert!(f.rebase(&tip, &fetched).is_err());
    }

    #[test]
    fn a_corrupt_or_redirected_repository_is_refused() {
        let f = fixture();
        let tip = commit(&f.store, &[("b.ts", "bee!\n")], "mine");
        let fetched = f.fetch();
        let made = |message| {
            let tree = git(&fetched, &["rev-parse", "HEAD^{tree}"]);
            git(&fetched, &["commit-tree", &tree, "-m", message])
        };
        let (a, b) = (made("a"), made("b"));
        let loose = |id: &str| fetched.join("objects").join(&id[..2]).join(&id[2..]);
        std::fs::remove_file(loose(&a)).unwrap();
        std::fs::copy(loose(&b), loose(&a)).unwrap();
        git(
            &fetched,
            &["update-ref", "--no-deref", "refs/remotes/origin/main", &b],
        );
        std::fs::write(fetched.join("refs/remotes/origin/main"), format!("{a}\n")).unwrap();
        let why = f.rebase(&tip, &fetched).err().expect("a wrong object");
        assert!(why.contains("hash"), "{why}");

        std::fs::write(fetched.join("refs/remotes/origin/main"), format!("{b}\n")).unwrap();
        std::fs::create_dir_all(fetched.join("objects/info")).unwrap();
        std::fs::write(fetched.join("objects/info/alternates"), "/elsewhere\n").unwrap();
        std::fs::remove_dir_all(f.scratch()).unwrap();
        let why = f.rebase(&tip, &fetched).err().expect("alternates");
        assert!(why.contains("alternates"), "{why}");
    }

    #[test]
    fn the_store_is_not_written() {
        let f = fixture();
        let tip = commit(&f.store, &[("a.ts", &edited("two", "TWO"))], "mine");
        commit(&f.upstream, &[("b.ts", "bee!\n")], "theirs");
        let fetched = f.fetch();
        let before = git(&f.store, &["count-objects", "-v"]);
        assert!(matches!(f.rebase(&tip, &fetched), Ok(Rebase::Same(_))));
        assert_eq!(git(&f.store, &["count-objects", "-v"]), before);
    }

    /// A version with one change, rebased onto a moved upstream.
    fn rebased() -> (Fixture, PathBuf, Rebased) {
        let f = fixture();
        let tip = commit(&f.store, &[("a.ts", &edited("two", "TWO"))], "mine");
        commit(&f.upstream, &[("b.ts", "bee!\n")], "theirs");
        let fetched = f.fetch();
        let Ok(Rebase::Same(r)) = f.rebase(&tip, &fetched) else {
            panic!("not the same");
        };
        (f, fetched, r)
    }

    #[test]
    fn write_branch_gives_git_a_pushable_branch() {
        let (f, fetched, r) = rebased();
        let branch = "pidroid/x-abc123";
        write_branch(&fetched, &f.scratch(), &r, branch).unwrap();
        let tip = r.commits[0].to_string();
        assert_eq!(git(&fetched, &["rev-parse", branch]), tip);
        assert_eq!(
            git(&fetched, &["log", "--format=%s", branch]),
            "mine\ntheirs"
        );
        git(
            &fetched,
            &["fsck", "--connectivity-only", "--no-dangling", &tip],
        );
        write_branch(&fetched, &f.scratch(), &r, branch).unwrap();
    }

    #[test]
    fn a_branch_at_another_commit_is_kept() {
        let (f, fetched, r) = rebased();
        git(&fetched, &["branch", "mine", "HEAD"]);
        assert!(write_branch(&fetched, &f.scratch(), &r, "mine").is_err());
        assert_eq!(git(&fetched, &["rev-parse", "mine"]), f.upstream_tip());
    }

    #[test]
    fn a_symlinked_refs_directory_is_not_written_through() {
        let (f, fetched, r) = rebased();
        let outside = f.dir.path().join("outside");
        std::fs::rename(fetched.join("refs"), &outside).unwrap();
        std::os::unix::fs::symlink(&outside, fetched.join("refs")).unwrap();
        assert!(write_branch(&fetched, &f.scratch(), &r, "mine").is_err());
        assert!(!outside.join("heads/mine").exists());
    }

    #[test]
    fn a_bad_branch_name_is_refused() {
        let (f, fetched, r) = rebased();
        let before = git(&fetched, &["count-objects", "-v"]);
        for name in ["../x", "a..b", "", "/x", "x.lock"] {
            assert!(
                write_branch(&fetched, &f.scratch(), &r, name).is_err(),
                "{name:?}"
            );
        }
        assert_eq!(git(&fetched, &["count-objects", "-v"]), before);
        assert_eq!(
            git(&fetched, &["for-each-ref", "refs/heads"])
                .lines()
                .count(),
            1
        );
    }
}
