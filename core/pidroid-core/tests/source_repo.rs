//! The store and the working copy `jsbuild::repo::seed` makes from the base's shipped pack, and the write grant the
//! agent sets on the working copy once.

use crate::common;

use std::path::{Path, PathBuf};
use std::process::Command;

use pidroid_core::agent::Agent;
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::path::Verb;
use pidroid_core::jsbuild::repo::{base_tag, seed, store_dir, SeedReport, ORIGIN};
use pidroid_core::jsbuild::{BaseManifest, BaseTree};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_AUTHOR_NAME", "Ann")
        .env("GIT_AUTHOR_EMAIL", "ann@example.com")
        .env("GIT_COMMITTER_NAME", "Ann")
        .env("GIT_COMMITTER_EMAIL", "ann@example.com")
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

/// A base whose `repo/` holds a pack of the tip commit of a fresh repository (the commit and its tree, never its
/// parents, as `pack-repo.mjs` writes it). With `dirty`, the tip sits on a second commit that the pack holds too
/// (as a commit object only), like the synthetic commit of a dirty build.
fn base(dir: &Path, files: &[(&str, &str)], dirty: bool) -> BaseTree {
    let src = dir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    git(&src, &["init", "-q", "-b", "main", "."]);
    for (name, text) in files {
        let p = src.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    git(&src, &["add", "-A"]);
    git(&src, &["commit", "-q", "-m", "shipped"]);
    let head = git(&src, &["rev-parse", "HEAD"]);
    let mut tip = head.clone();
    let mut extra = Vec::new();
    if dirty {
        std::fs::write(src.join("dirty.txt"), "edited\n").unwrap();
        git(&src, &["add", "-A"]);
        git(
            &src,
            &["commit", "-q", "-m", "Uncommitted changes in this build"],
        );
        tip = git(&src, &["rev-parse", "HEAD"]);
        extra.push(head);
    }
    let out = dir.join("base").join("repo");
    std::fs::create_dir_all(&out).unwrap();
    let mut list = git(&src, &["rev-list", "--objects", "-n1", &tip]);
    for id in extra {
        list.push('\n');
        list.push_str(&id);
    }
    let mut child = Command::new("git")
        .args(["pack-objects", "-q", "--threads=1"])
        .arg(out.join("pack"))
        .current_dir(&src)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(format!("{list}\n").as_bytes())
        .unwrap();
    let packed = child.wait_with_output().unwrap();
    assert!(packed.status.success());
    std::fs::write(out.join("commit"), &tip).unwrap();
    BaseTree {
        dir: dir.join("base"),
        manifest: BaseManifest {
            files: Default::default(),
            build_commit: tip.clone(),
            repo_commit: tip,
            interface_version: 1,
            rolldown: String::new(),
            quickjs: String::new(),
        },
    }
}

struct Env {
    root: tempfile::TempDir,
}

impl Env {
    fn new() -> Env {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("js")).unwrap();
        Env { root }
    }
    fn files(&self) -> PathBuf {
        self.root.path().join("vfs").join("files")
    }
    fn copy(&self) -> PathBuf {
        self.files().join("repos").join("pidroid")
    }
    fn seed(&self, base: &BaseTree) -> SeedReport {
        seed(self.root.path(), &self.files(), base).unwrap()
    }
}

#[test]
fn first_start_creates_a_clean_working_copy() {
    let env = Env::new();
    let work = tempfile::tempdir().unwrap();
    let base = base(work.path(), &[("a.txt", "a\n"), ("d/b.txt", "b\n")], false);
    assert_eq!(env.seed(&base), SeedReport::Created);
    let copy = env.copy();
    assert_eq!(git(&copy, &["status", "--porcelain"]), "");
    assert_eq!(git(&copy, &["log", "--oneline"]).lines().count(), 1);
    assert_eq!(git(&copy, &["tag"]), base_tag(&base.manifest.repo_commit),);
    assert_eq!(git(&copy, &["remote", "get-url", "origin"]), ORIGIN);
    assert_eq!(git(&copy, &["branch", "--show-current"]), "main");
    assert_eq!(
        git(&copy, &["rev-parse", "HEAD"]),
        base.manifest.repo_commit
    );
    assert_eq!(
        std::fs::read_to_string(copy.join("d/b.txt")).unwrap(),
        "b\n"
    );
    assert_eq!(git(&copy, &["fsck", "--no-dangling"]), "");
    // The store has the commit, and no seed folder is left.
    let store = store_dir(env.root.path());
    assert_eq!(
        git(
            &store,
            &["rev-parse", "--verify", &base.manifest.repo_commit]
        ),
        base.manifest.repo_commit
    );
    let leftovers: Vec<_> = std::fs::read_dir(env.files().join("repos"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(leftovers, ["pidroid"]);
}

#[test]
fn a_dirty_build_is_shallow_at_the_commit_it_sits_on() {
    let env = Env::new();
    let work = tempfile::tempdir().unwrap();
    let base = base(work.path(), &[("a.txt", "a\n")], true);
    assert_eq!(env.seed(&base), SeedReport::Created);
    let copy = env.copy();
    let head = git(&work.path().join("src"), &["rev-parse", "HEAD~1"]);
    assert_eq!(
        std::fs::read_to_string(copy.join(".git/shallow")).unwrap(),
        format!("{head}\n")
    );
    assert_eq!(
        std::fs::read_to_string(store_dir(env.root.path()).join("shallow")).unwrap(),
        format!("{head}\n")
    );
    assert_eq!(git(&copy, &["log", "--oneline"]).lines().count(), 2);
    assert_eq!(git(&copy, &["status", "--porcelain"]), "");
}

#[test]
fn second_start_changes_nothing() {
    let env = Env::new();
    let work = tempfile::tempdir().unwrap();
    let base = base(work.path(), &[("a.txt", "a\n")], false);
    assert_eq!(env.seed(&base), SeedReport::Created);
    let before = snapshot(&env.copy());
    let store_before = snapshot(&store_dir(env.root.path()));
    assert_eq!(env.seed(&base), SeedReport::Unchanged);
    assert_eq!(snapshot(&env.copy()), before);
    assert_eq!(snapshot(&store_dir(env.root.path())), store_before);
}

/// Every file under `dir` with its bytes (and modified time), sorted.
fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>, std::time::SystemTime)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let e = e.unwrap();
            let meta = std::fs::symlink_metadata(e.path()).unwrap();
            if meta.is_dir() {
                stack.push(e.path());
            } else {
                out.push((
                    e.path().strip_prefix(dir).unwrap().display().to_string(),
                    std::fs::read(e.path()).unwrap_or_default(),
                    meta.modified().unwrap(),
                ));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn update_adds_the_new_pack_and_tag_only() {
    let env = Env::new();
    let work = tempfile::tempdir().unwrap();
    let old = base(&work.path().join("old"), &[("a.txt", "a\n")], false);
    assert_eq!(env.seed(&old), SeedReport::Created);
    let copy = env.copy();
    std::fs::write(copy.join("a.txt"), "user commit\n").unwrap();
    git(&copy, &["commit", "-q", "-am", "mine"]);
    git(&copy, &["branch", "side"]);
    std::fs::write(copy.join("a.txt"), "uncommitted\n").unwrap();
    let head = git(&copy, &["rev-parse", "HEAD"]);
    let before = snapshot(&copy);

    let new = base(&work.path().join("new"), &[("a.txt", "new a\n")], false);
    assert_eq!(env.seed(&new), SeedReport::Updated);
    // Besides the new pack, its index, the tag and the shallow file, every file is as it was.
    let changed: Vec<String> = snapshot(&copy)
        .into_iter()
        .filter(|f| !before.contains(f))
        .map(|f| f.0)
        .collect();
    assert_eq!(changed.len(), 4, "{changed:?}");
    assert!(
        changed.iter().all(|p| p.starts_with(".git/")),
        "{changed:?}"
    );
    assert_eq!(git(&copy, &["rev-parse", "HEAD"]), head);
    assert_eq!(git(&copy, &["branch", "--list"]).lines().count(), 2);
    assert_eq!(
        std::fs::read_to_string(copy.join("a.txt")).unwrap(),
        "uncommitted\n"
    );
    assert_eq!(git(&copy, &["status", "--porcelain"]), "M a.txt");
    let tag = base_tag(&new.manifest.repo_commit);
    assert_eq!(
        git(&copy, &["rev-parse", &format!("{tag}^{{commit}}")]),
        new.manifest.repo_commit
    );
    assert_eq!(git(&copy, &["log", "--oneline", &tag]).lines().count(), 1);
    // Again: nothing more.
    assert_eq!(env.seed(&new), SeedReport::Unchanged);
}

#[test]
fn update_never_overwrites_an_existing_tag() {
    let env = Env::new();
    let work = tempfile::tempdir().unwrap();
    let old = base(&work.path().join("old"), &[("a.txt", "a\n")], false);
    env.seed(&old);
    let new = base(&work.path().join("new"), &[("a.txt", "new a\n")], false);
    let tag = base_tag(&new.manifest.repo_commit);
    let mine = old.manifest.repo_commit.clone();
    std::fs::write(
        env.copy().join(".git/refs/tags").join(&tag),
        format!("{mine}\n"),
    )
    .unwrap();
    env.seed(&new);
    assert_eq!(
        git(&env.copy(), &["rev-parse", &tag]),
        mine,
        "the user's tag stays"
    );
}

#[test]
fn a_cut_off_seed_is_cleaned_up() {
    let env = Env::new();
    let work = tempfile::tempdir().unwrap();
    let base = base(work.path(), &[("a.txt", "a\n")], false);
    let leftover = env.root.path().join("js/working-copy.tmp");
    std::fs::create_dir_all(leftover.join(".git")).unwrap();
    std::fs::write(leftover.join("half.txt"), "x").unwrap();
    // A folder of the user's whose name looks like a scratch folder is theirs.
    let users = env.files().join("repos").join(".pidroid-seed-1");
    std::fs::create_dir_all(&users).unwrap();
    std::fs::write(users.join("notes.txt"), "mine").unwrap();
    assert_eq!(env.seed(&base), SeedReport::Created);
    assert!(!leftover.exists());
    assert_eq!(std::fs::read(users.join("notes.txt")).unwrap(), b"mine");
    assert_eq!(git(&env.copy(), &["status", "--porcelain"]), "");
}

#[test]
fn a_non_repo_folder_is_left_alone() {
    let env = Env::new();
    let work = tempfile::tempdir().unwrap();
    let base = base(work.path(), &[("a.txt", "a\n")], false);
    std::fs::create_dir_all(env.copy()).unwrap();
    std::fs::write(env.copy().join("notes.txt"), "mine\n").unwrap();
    let before = snapshot(&env.copy());
    assert_eq!(env.seed(&base), SeedReport::NotARepo);
    assert_eq!(snapshot(&env.copy()), before);
    assert!(!env.copy().join(".git").exists());
}

#[cfg(unix)]
#[test]
fn a_symlinked_git_directory_is_left_alone() {
    let env = Env::new();
    let work = tempfile::tempdir().unwrap();
    let base = base(work.path(), &[("a.txt", "a\n")], false);
    let elsewhere = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(elsewhere.path().join("objects/pack")).unwrap();
    std::fs::create_dir_all(elsewhere.path().join("refs/tags")).unwrap();
    std::fs::create_dir_all(env.copy()).unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), env.copy().join(".git")).unwrap();
    assert_eq!(env.seed(&base), SeedReport::NotARepo);
    assert_eq!(
        std::fs::read_dir(elsewhere.path().join("objects/pack"))
            .unwrap()
            .count(),
        0
    );
    assert_eq!(
        std::fs::read_dir(elsewhere.path().join("refs/tags"))
            .unwrap()
            .count(),
        0
    );
}

#[tokio::test]
async fn the_write_grant_is_set_once() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = || {
        let mut cfg = common::test_config(dir.path(), "http://127.0.0.1:9");
        cfg.debug_skip_source_repo = false;
        cfg
    };
    let is_ours = |g: &pidroid_core::broker::Grant| {
        g.verb == Verb::Write
            && g.path.to_string() == "/fs/files/repos/pidroid"
            && g.mode == Mode::Allow
    };
    let agent = common::within("start", Agent::start(cfg())).await.unwrap();
    let grants = agent.grants();
    let ours: Vec<_> = grants.list().unwrap().into_iter().filter(is_ours).collect();
    assert_eq!(ours.len(), 1);
    assert!(dir.path().join("vfs/files/repos/pidroid/.git").is_dir());
    grants.revoke(ours[0].id).unwrap();
    drop(grants);
    common::within("close", agent.close()).await.unwrap();

    let agent = common::within("restart", Agent::start(cfg()))
        .await
        .unwrap();
    assert!(agent
        .grants()
        .list()
        .unwrap()
        .into_iter()
        .all(|g| !is_ours(&g)));
    common::within("close", agent.close()).await.unwrap();

    // A working copy the user deleted comes back at the next start, without the grant they revoked.
    std::fs::remove_dir_all(dir.path().join("vfs/files/repos/pidroid")).unwrap();
    let agent = common::within("restart", Agent::start(cfg()))
        .await
        .unwrap();
    assert!(dir.path().join("vfs/files/repos/pidroid/.git").is_dir());
    assert!(agent
        .grants()
        .list()
        .unwrap()
        .into_iter()
        .all(|g| !is_ours(&g)));
    common::within("close", agent.close()).await.unwrap();
}

/// The pack this build ships, through `install_base` as the start does it.
#[test]
fn the_shipped_pack_makes_a_clean_working_copy() {
    let root = tempfile::tempdir().unwrap();
    let base = pidroid_core::jsbuild::install_base(root.path()).unwrap();
    let copy = root.path().join("vfs/files/repos/pidroid");
    assert_eq!(git(&copy, &["status", "--porcelain"]), "");
    assert_eq!(
        git(&copy, &["rev-parse", "HEAD"]),
        base.manifest.repo_commit
    );
    assert_eq!(git(&copy, &["tag"]), base_tag(&base.manifest.repo_commit));
    assert!(copy.join("runtime-js/src").is_dir());
    let store = store_dir(root.path());
    assert_eq!(
        git(&store, &["cat-file", "-t", &base.manifest.repo_commit]),
        "commit"
    );
}

/// A repository whose `dir` (`refs` or `objects`) is a symlink to a folder outside it.
#[cfg(unix)]
fn symlinked_part_is_not_written_through(part: &str) {
    let env = Env::new();
    let work = tempfile::tempdir().unwrap();
    let base = base(work.path(), &[("a.txt", "a\n")], false);
    let elsewhere = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(elsewhere.path().join("pack")).unwrap();
    std::fs::create_dir_all(elsewhere.path().join("tags")).unwrap();
    std::fs::create_dir_all(elsewhere.path().join("objects/pack")).unwrap();
    std::fs::create_dir_all(elsewhere.path().join("refs/tags")).unwrap();
    let git_dir = env.copy().join(".git");
    for sub in ["objects/pack", "refs/tags"] {
        std::fs::create_dir_all(git_dir.join(sub)).unwrap();
    }
    std::fs::remove_dir_all(git_dir.join(part)).unwrap();
    let target = if part == "refs" { "refs" } else { "objects" };
    std::os::unix::fs::symlink(elsewhere.path().join(target), git_dir.join(part)).unwrap();
    assert_eq!(env.seed(&base), SeedReport::NotARepo);
    for sub in ["objects/pack", "refs/tags"] {
        assert_eq!(
            std::fs::read_dir(elsewhere.path().join(sub))
                .unwrap()
                .count(),
            0,
            "{sub}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_symlinked_refs_directory_is_left_alone() {
    symlinked_part_is_not_written_through("refs");
}

#[cfg(unix)]
#[test]
fn a_symlinked_objects_directory_is_left_alone() {
    symlinked_part_is_not_written_through("objects");
}

#[cfg(unix)]
#[test]
fn a_planted_symlink_at_a_temp_name_is_not_written_through() {
    let env = Env::new();
    let work = tempfile::tempdir().unwrap();
    let old = base(&work.path().join("old"), &[("a.txt", "a\n")], false);
    env.seed(&old);
    let new = base(&work.path().join("new"), &[("a.txt", "new\n")], false);
    let victim = env.root.path().join("victim.txt");
    std::fs::write(&victim, "keep\n").unwrap();
    let git_dir = env.copy().join(".git");
    let pid = std::process::id();
    for planted in [
        git_dir.join(format!("pidroid-tag-{pid}.tmp")),
        git_dir
            .join("objects/pack")
            .join(format!("tmp_pack_pidroid_{pid}")),
        git_dir.join("shallow.pidroid-tmp"),
    ] {
        std::os::unix::fs::symlink(&victim, planted).unwrap();
    }
    assert_eq!(env.seed(&new), SeedReport::Updated);
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep\n");
    let tag = base_tag(&new.manifest.repo_commit);
    assert_eq!(
        git(&env.copy(), &["rev-parse", &tag]),
        new.manifest.repo_commit
    );
}

#[test]
fn a_missing_tag_is_added_on_a_later_start() {
    let env = Env::new();
    let work = tempfile::tempdir().unwrap();
    let old = base(&work.path().join("old"), &[("a.txt", "a\n")], false);
    env.seed(&old);
    let new = base(&work.path().join("new"), &[("a.txt", "new\n")], false);
    assert_eq!(env.seed(&new), SeedReport::Updated);
    let tag = base_tag(&new.manifest.repo_commit);
    std::fs::remove_file(env.copy().join(".git/refs/tags").join(&tag)).unwrap();
    assert_eq!(env.seed(&new), SeedReport::Updated);
    assert_eq!(
        git(&env.copy(), &["rev-parse", &tag]),
        new.manifest.repo_commit
    );
    assert_eq!(env.seed(&new), SeedReport::Unchanged);
}
