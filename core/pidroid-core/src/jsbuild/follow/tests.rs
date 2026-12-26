use std::panic::{AssertUnwindSafe, catch_unwind};
use std::process::Command;

use super::super::reconcile::test_git;
use super::super::{BaseManifest, BaseTree};
use super::*;

/// What the shipped tree of a test version holds: `(path, content)`, a path starting with `@` being a symlink.
type Files = [(&'static str, &'static str)];

const V1: &Files = &[
    ("a.txt", "one\n"),
    ("keep.txt", "keep\n"),
    ("gone.txt", "gone\n"),
    ("d/only.txt", "only\n"),
    ("f2d", "a file\n"),
    ("d2f/x", "x\n"),
    ("@link", "keep.txt"),
];
const V2: &Files = &[
    ("a.txt", "two\n"),
    ("keep.txt", "keep\n"),
    ("n/added.txt", "added\n"),
    ("f2d/inner", "inner\n"),
    ("d2f", "now a file\n"),
    ("@link", "keep.txt"),
];
const V3: &Files = &[
    ("a.txt", "three\n"),
    ("keep.txt", "keep\n"),
    ("z.txt", "z\n"),
];

/// A base whose `repo/` holds a pack of one commit and its tree, as `pack-repo.mjs` writes it. With `parent`, the
/// commit sits on a commit the pack holds without its tree, as a dirty build's does.
fn base(dir: &Path, files: &Files, dirty: bool) -> BaseTree {
    let src = dir.join("src");
    test_git::init(&src);
    let git = |args: &[&str]| test_git::run(&src, args, &[]);
    for (name, text) in files {
        let link = name.strip_prefix('@');
        let at = src.join(link.unwrap_or(name));
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        match link {
            Some(_) => std::os::unix::fs::symlink(text, &at).unwrap(),
            None => std::fs::write(&at, text).unwrap(),
        }
    }
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "shipped"]);
    let head = git(&["rev-parse", "HEAD"]);
    let (mut tip, mut extra) = (head.clone(), None);
    if dirty {
        std::fs::write(src.join("dirty.txt"), "edited\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "Uncommitted changes in this build"]);
        tip = git(&["rev-parse", "HEAD"]);
        extra = Some(head);
    }
    let out = dir.join("base").join("repo");
    std::fs::create_dir_all(&out).unwrap();
    let mut list = git(&["rev-list", "--objects", "-n1", &tip]);
    if let Some(id) = extra {
        list = format!("{list}\n{id}");
    }
    let mut child = Command::new("git")
        .args(["pack-objects", "-q", "--threads=1"])
        .arg(out.join("pack"))
        .current_dir(&src)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(format!("{list}\n").as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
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

/// Disk space that is never low.
fn plenty() -> DiskSpace {
    DiskSpace::new(|_| Ok(u64::MAX))
}

struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    /// A data directory seeded with `v1` and then, after `user` had the folder, with `v2`.
    fn new() -> Env {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("js")).unwrap();
        Env { dir }
    }
    fn root(&self) -> &Path {
        self.dir.path()
    }
    fn files(&self) -> PathBuf {
        self.root().join("vfs").join("files")
    }
    fn work(&self) -> PathBuf {
        work_dir(&self.files())
    }
    /// Seeds the repositories from a new base of `files` and returns its commit.
    fn seed(&self, files: &Files) -> String {
        self.seed_build(files, false)
    }
    fn seed_build(&self, files: &Files, dirty: bool) -> String {
        let at = tempfile::tempdir().unwrap();
        let base = base(at.path(), files, dirty);
        repo::seed(self.root(), &self.files(), &base).unwrap();
        base.manifest.repo_commit
    }
    fn git(&self, args: &[&str]) -> String {
        test_git::run(&self.work(), args, &[])
    }
    fn write(&self, path: &str, text: &str) {
        let at = self.work().join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.work().join(path)).unwrap()
    }
    fn evaluate(&self, to: &str) -> Plan {
        evaluate(self.root(), &self.work(), parse(to).unwrap()).unwrap()
    }
    fn follow(&self, to: &str) {
        follow(self.root(), &self.files(), to, &plenty()).unwrap();
    }
    fn record(&self) -> Record {
        read_record(self.root())
    }
    fn why(&self) -> Option<String> {
        owed_notice(self.root()).map(|n| n["why"].as_str().unwrap().to_string())
    }
}

/// Every file and directory below `dir` with its content, but the index's bytes (its `stat`s differ run to run).
fn snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(dir: &Path, at: &str, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            let path = format!("{at}{name}");
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                out.insert(format!("{path}/"), Vec::new());
                walk(&entry.path(), &format!("{path}/"), out);
            } else if kind.is_symlink() {
                let target = std::fs::read_link(entry.path()).unwrap();
                out.insert(path, target.to_string_lossy().into_owned().into_bytes());
            } else {
                out.insert(path, std::fs::read(entry.path()).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, "", &mut out);
    out
}

/// The folder without the index's bytes, and what the index lists.
fn state(env: &Env) -> (BTreeMap<String, Vec<u8>>, String) {
    let mut files = snapshot(&env.work());
    files.remove(".git/index");
    (files, env.git(&["ls-files", "-s"]))
}

/// `v1` seeded, `user` run on the folder, `v2` seeded; the plan for `v2`, checked to change nothing.
fn plan_after(user: impl FnOnce(&Env)) -> (Env, String, Plan) {
    let env = Env::new();
    env.seed(V1);
    user(&env);
    let to = env.seed(V2);
    let before = snapshot(&env.work());
    let plan = env.evaluate(&to);
    assert_eq!(snapshot(&env.work()), before, "evaluating changes nothing");
    (env, to, plan)
}

fn behind_because(user: impl FnOnce(&Env)) -> Why {
    match plan_after(user).2 {
        Plan::Behind(why) => why,
        other => panic!("{other:?}"),
    }
}

fn moves(user: impl FnOnce(&Env)) {
    let plan = plan_after(user).2;
    assert!(matches!(plan, Plan::Move(_)), "{plan:?}");
}

fn commit(env: &Env, message: &str) {
    env.git(&["add", "-A"]);
    env.git(&["commit", "-q", "-m", message]);
}

#[test]
fn untouched_main_moves() {
    moves(|_| {});
}

/// What `git status` of 2.1.0's `git` tool leaves: the symlink recorded as a regular file.
#[test]
fn a_symlink_the_git_tool_recorded_as_a_file_still_moves() {
    moves(|env| {
        let id = env.git(&["rev-parse", "HEAD:link"]);
        env.git(&["update-index", "--cacheinfo", &format!("100644,{id},link")]);
    });
}

#[test]
fn another_branch_at_a_shipped_commit_moves() {
    moves(|env| {
        env.git(&["checkout", "-q", "-b", "feature/mine"]);
    });
    moves(|env| {
        env.git(&["pack-refs", "--all"]);
    });
}

#[test]
fn two_versions_behind_still_moves() {
    let env = Env::new();
    env.seed(V1);
    env.seed(V2);
    let v3 = env.seed(V3);
    env.follow(&v3);
    assert_eq!(env.git(&["rev-parse", "main"]), v3);
    assert_eq!(env.git(&["status", "--porcelain"]), "");
}

#[test]
fn own_commit_is_behind() {
    let why = behind_because(|env| {
        env.write("a.txt", "mine\n");
        commit(env, "mine");
    });
    assert_eq!(why, Why::Commits);
}

#[test]
fn ahead_of_new_is_current() {
    let env = Env::new();
    env.seed(V1);
    let to = env.seed(V2);
    env.follow(&to);
    env.write("a.txt", "mine\n");
    commit(&env, "mine");
    assert_eq!(env.evaluate(&to), Plan::Current);
    env.git(&["checkout", "-q", "--detach"]);
    assert_eq!(env.evaluate(&to), Plan::Current);
}

#[test]
fn current_means_head_has_the_carried_over_commits() {
    let env = Env::new();
    env.seed(V1);
    let to = env.seed(V2);
    env.follow(&to);
    let name = repo::rebased_name(&to);
    // No ref yet.
    assert!(!is_current(&env.files(), &name));
    env.write("a.txt", "mine\n");
    commit(&env, "mine");
    env.git(&["update-ref", &repo::rebased_ref(&to), "HEAD"]);
    assert!(is_current(&env.files(), &name));
    // A commit on top still has them; the new version alone does not.
    env.write("a.txt", "more\n");
    commit(&env, "more");
    assert!(is_current(&env.files(), &name));
    env.git(&["checkout", "-q", "--detach", &to]);
    assert!(!is_current(&env.files(), &name));
}

#[test]
fn unstaged_edit() {
    assert_eq!(
        behind_because(|env| env.write("keep.txt", "edited\n")),
        Why::Uncommitted
    );
    // The same length as the shipped content.
    assert_eq!(
        behind_because(|env| env.write("keep.txt", "peek\n")),
        Why::Uncommitted
    );
}

#[test]
fn staged_edit() {
    let why = behind_because(|env| {
        env.write("keep.txt", "edited\n");
        env.git(&["add", "keep.txt"]);
    });
    assert_eq!(why, Why::Uncommitted);
}

#[test]
fn staged_then_reverted_in_work_tree() {
    let why = behind_because(|env| {
        env.write("keep.txt", "edited\n");
        env.git(&["add", "keep.txt"]);
        env.write("keep.txt", "keep\n");
    });
    assert_eq!(why, Why::Uncommitted);
}

#[test]
fn staged_new_file_and_intent_to_add() {
    for add in [&["add", "new.txt"][..], &["add", "-N", "new.txt"]] {
        let why = behind_because(|env| {
            env.write("new.txt", "new\n");
            env.git(add);
        });
        assert_eq!(why, Why::Uncommitted);
    }
}

#[test]
fn a_missing_index_is_uncommitted() {
    let why = behind_because(|env| {
        std::fs::remove_file(env.work().join(".git/index")).unwrap();
    });
    assert_eq!(why, Why::Uncommitted);
}

#[test]
fn deleted_tracked_file() {
    let why = behind_because(|env| {
        std::fs::remove_file(env.work().join("gone.txt")).unwrap();
    });
    assert_eq!(why, Why::Uncommitted);
}

#[test]
fn untracked_elsewhere_still_moves() {
    moves(|env| {
        env.write("notes.txt", "n\n");
        env.write("n/other.txt", "o\n");
    });
}

#[test]
fn untracked_at_added_path() {
    // Identical content blocks too.
    for text in ["mine\n", "added\n"] {
        let why = behind_because(|env| env.write("n/added.txt", text));
        assert_eq!(why, Why::InTheWay(vec!["n/added.txt".into()], 1));
    }
}

#[test]
fn ignored_file_at_added_path() {
    let why = behind_because(|env| {
        env.write(".git/info/exclude", "n/\n");
        env.write("n/added.txt", "mine\n");
    });
    assert_eq!(why, Why::InTheWay(vec!["n/added.txt".into()], 1));
}

#[test]
fn file_where_a_directory_is_needed() {
    assert_eq!(
        behind_because(|env| env.write("n", "mine\n")),
        Why::InTheWay(vec!["n".into()], 1)
    );
}

#[test]
fn untracked_inside_a_directory_that_becomes_a_file() {
    assert_eq!(
        behind_because(|env| env.write("d2f/mine", "mine\n")),
        Why::InTheWay(vec!["d2f".into()], 1)
    );
    assert_eq!(
        behind_because(|env| std::fs::create_dir(env.work().join("d2f/empty")).unwrap()),
        Why::InTheWay(vec!["d2f".into()], 1)
    );
}

#[test]
fn detached_head() {
    let why = behind_because(|env| {
        env.git(&["checkout", "-q", "--detach"]);
    });
    assert_eq!(why, Why::Detached);
}

#[test]
fn symbolic_head_outside_heads_is_detached() {
    let why = behind_because(|env| {
        env.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        env.git(&["symbolic-ref", "HEAD", "refs/remotes/origin/main"]);
    });
    assert_eq!(why, Why::Detached);
    // A branch that only names another ref is not one to write either.
    let why = behind_because(|env| {
        env.write(".git/refs/heads/alias", "ref: refs/heads/main\n");
        env.write(".git/HEAD", "ref: refs/heads/alias\n");
    });
    assert_eq!(why, Why::Detached);
}

#[test]
fn merge_in_progress() {
    let why = behind_because(|env| {
        let head = env.git(&["rev-parse", "HEAD"]);
        env.write(".git/MERGE_HEAD", &format!("{head}\n"));
    });
    assert_eq!(why, Why::Busy);
}

#[test]
fn conflicted_index() {
    let why = behind_because(|env| {
        let id = env.git(&["rev-parse", "HEAD:keep.txt"]);
        let input = format!("0 {}\tkeep.txt\n100644 {id} 1\tkeep.txt\n", "0".repeat(40));
        let mut child = Command::new("git")
            .args(["update-index", "--index-info"])
            .current_dir(env.work())
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        assert!(child.wait().unwrap().success());
    });
    assert_eq!(why, Why::Uncommitted);
}

#[test]
fn a_lock_is_busy() {
    for lock in [
        "index.lock",
        "HEAD.lock",
        "packed-refs.lock",
        "refs/heads/main.lock",
    ] {
        let why = behind_because(|env| env.write(&format!(".git/{lock}"), ""));
        assert_eq!(why, Why::Busy, "{lock}");
    }
}

#[test]
fn orphan_branch() {
    let why = behind_because(|env| {
        env.git(&["checkout", "-q", "--orphan", "new"]);
    });
    assert_eq!(why, Why::Commits);
}

#[test]
fn dirty_build_parent_tip() {
    let env = Env::new();
    env.seed_build(V1, true);
    // The commit under the dirty build's is in the pack, without its tree.
    let parent = env.git(&["cat-file", "-p", "HEAD"]);
    let parent = parent
        .lines()
        .find_map(|l| l.strip_prefix("parent "))
        .unwrap()
        .to_string();
    env.write(".git/refs/heads/main", &format!("{parent}\n"));
    let to = env.seed(V2);
    assert_eq!(env.evaluate(&to), Plan::Behind(Why::Commits));
}

#[test]
fn history_over_the_walk_limit_is_behind() {
    let why = behind_because(|env| {
        let mut input = String::new();
        for n in 0..=MAX_ANCESTRY {
            input.push_str(&format!(
                "commit refs/heads/main\ncommitter Ann <ann@example.com> {n} +0000\ndata 1\nc\n{}\n",
                if n == 0 { "from refs/heads/main^0\n" } else { "" }
            ));
        }
        let mut child = Command::new("git")
            .args(["fast-import", "--quiet"])
            .current_dir(env.work())
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        assert!(child.wait().unwrap().success());
    });
    assert_eq!(why, Why::Commits);
}

/// A proposal's commit reaches the store as loose objects, so it never counts as shipped.
#[test]
fn proposal_import_is_not_shipped() {
    let env = Env::new();
    let v1 = parse(&env.seed(V1)).unwrap();
    env.write("a.txt", "mine\n");
    commit(&env, "mine");
    let mine = parse(&env.git(&["rev-parse", "HEAD"])).unwrap();
    let into = git::open_isolated(&repo::store_dir(env.root())).unwrap();
    let from = git::open_isolated(&env.work()).unwrap();
    git::import(&from, &into, mine, v1, git::ImportCaps::default()).unwrap();
    assert!(into.has_object(mine));
    let to = env.seed(V2);
    assert_eq!(env.evaluate(&to), Plan::Behind(Why::Commits));
}

#[test]
fn missing_working_copy_is_skip() {
    let env = Env::new();
    let to = env.seed(V1);
    std::fs::remove_dir_all(env.work()).unwrap();
    assert_eq!(env.evaluate(&to), Plan::Skip);
    env.follow(&to);
    assert_eq!(env.record(), Record::default());
}

#[test]
fn store_without_new_commit_is_skip() {
    let env = Env::new();
    env.seed(V1);
    assert_eq!(env.evaluate(&"1".repeat(40)), Plan::Skip);
}

#[test]
fn move_updates_files_index_and_branch() {
    let env = Env::new();
    let v1 = env.seed(V1);
    env.write("notes.txt", "n\n");
    env.write(".git/info/exclude", "ignored\n");
    env.write("ignored", "i\n");
    env.git(&["branch", "other"]);
    let v2 = env.seed(V2);
    env.follow(&v2);
    assert_eq!(env.git(&["rev-parse", "main"]), v2);
    assert_eq!(env.git(&["rev-parse", "other"]), v1);
    assert_eq!(env.git(&["symbolic-ref", "HEAD"]), "refs/heads/main");
    assert_eq!(env.git(&["status", "--porcelain"]), "?? notes.txt");
    assert_eq!(env.read("a.txt"), "two\n");
    assert_eq!(env.read("f2d/inner"), "inner\n");
    assert_eq!(env.read("d2f"), "now a file\n");
    assert_eq!(env.read("notes.txt"), "n\n");
    assert_eq!(env.read("ignored"), "i\n");
    assert!(!env.work().join("gone.txt").exists());
    assert!(!env.work().join("d").exists());
    assert_eq!(
        env.git(&["rev-parse", &repo::base_tag(&v1)]),
        v1,
        "the old version keeps its tag"
    );
    env.git(&["fsck", "--no-dangling"]);
    assert_eq!(owed_notice(env.root()), None);
    assert_eq!(env.record().done, Some(v2));
    assert!(!env.root().join("js").join(STAGE).exists());
}

#[test]
fn symlink_entry_is_written_as_a_plain_file() {
    let env = Env::new();
    env.seed(V1);
    let mut v2 = V2.to_vec();
    v2.retain(|(p, _)| *p != "@link");
    v2.push(("@link", "a.txt"));
    let at = tempfile::tempdir().unwrap();
    let base = base(at.path(), &v2, false);
    repo::seed(env.root(), &env.files(), &base).unwrap();
    env.follow(&base.manifest.repo_commit);
    let link = env.work().join("link");
    assert!(std::fs::symlink_metadata(&link).unwrap().is_file());
    assert_eq!(env.read("link"), "a.txt");
    assert!(env.git(&["ls-files", "-s", "link"]).starts_with("120000"));
    assert_eq!(env.git(&["status", "--porcelain"]), "");
}

#[test]
fn never_runs_configured_filters() {
    let env = Env::new();
    env.seed(V1);
    let marker = env.root().join("ran");
    env.git(&[
        "config",
        "filter.x.smudge",
        &format!("touch {}; cat", marker.display()),
    ]);
    env.write(".git/info/attributes", "* filter=x\n");
    let v2 = env.seed(V2);
    env.follow(&v2);
    assert_eq!(env.record().done, Some(v2));
    assert!(!marker.exists());
}

#[test]
fn second_start_is_a_no_op_and_an_old_branch_stays() {
    let env = Env::new();
    let v1 = env.seed(V1);
    let v2 = env.seed(V2);
    env.follow(&v2);
    let before = snapshot(&env.work());
    env.follow(&v2);
    assert_eq!(snapshot(&env.work()), before);
    env.git(&["checkout", "-q", "-b", "back", &v1]);
    env.follow(&v2);
    assert_eq!(env.git(&["rev-parse", "back"]), v1);
}

#[test]
fn behind_is_recorded_once_and_again_after_the_next_update() {
    let env = Env::new();
    env.seed(V1);
    env.write("keep.txt", "edited\n");
    let v2 = env.seed(V2);
    env.follow(&v2);
    assert_eq!(env.why().as_deref(), Some("uncommitted"));
    clear_notice(env.root());
    env.follow(&v2);
    assert_eq!(env.why(), None);
    let v3 = env.seed(V3);
    env.follow(&v3);
    assert_eq!(env.why().as_deref(), Some("uncommitted"));
    assert_eq!(env.read("keep.txt"), "edited\n");
}

#[test]
fn a_bad_record_is_dropped() {
    let env = Env::new();
    env.seed(V1);
    let v2 = env.seed(V2);
    std::fs::write(record_path(env.root()), "not json").unwrap();
    env.follow(&v2);
    assert_eq!(env.record().done, Some(v2));
}

#[test]
fn low_storage_begins_no_move_and_records_nothing() {
    let env = Env::new();
    env.seed(V1);
    let v2 = env.seed(V2);
    let before = snapshot(&env.work());
    follow_with(
        env.root(),
        &env.files(),
        &v2,
        &DiskSpace::new(|_| Ok(0)),
        &mut |_| Ok(()),
    )
    .unwrap();
    assert_eq!(snapshot(&env.work()), before);
    assert_eq!(env.record(), Record::default());
    env.follow(&v2);
    assert_eq!(env.record().done, Some(v2));
}

/// An environment with `v1` in the folder and `v2` seeded, and an untracked file that must survive.
fn ready() -> (Env, String) {
    let env = Env::new();
    env.seed(V1);
    env.write("notes.txt", "n\n");
    let v2 = env.seed(V2);
    (env, v2)
}

/// How many steps an uncut move takes, and the folder it ends with.
fn uncut() -> (usize, BTreeMap<String, Vec<u8>>, String) {
    let (env, v2) = ready();
    let mut steps = 0;
    follow_with(env.root(), &env.files(), &v2, &plenty(), &mut |_| {
        steps += 1;
        Ok(())
    })
    .unwrap();
    let (mut files, index) = state(&env);
    normalize(&mut files);
    (steps, files, index)
}

/// Commit ids differ between runs only by time; the refs and objects that hold them are left out of comparisons.
fn normalize(files: &mut BTreeMap<String, Vec<u8>>) {
    files.retain(|path, _| !path.starts_with(".git/"));
}

#[test]
fn cut_at_every_step_then_restart() {
    let (steps, files, index) = uncut();
    assert!(steps > 10);
    for n in 1..=steps {
        let (env, v2) = ready();
        let mut at = 0;
        let cut = catch_unwind(AssertUnwindSafe(|| {
            follow_with(env.root(), &env.files(), &v2, &plenty(), &mut |_| {
                at += 1;
                assert!(at != n, "cut");
                Ok(())
            })
        }));
        assert!(cut.is_err(), "step {n}");
        env.follow(&v2);
        let (mut have, have_index) = state(&env);
        assert_eq!(env.git(&["rev-parse", "main"]), v2, "step {n}");
        assert_eq!(
            env.git(&["status", "--porcelain"]),
            "?? notes.txt",
            "step {n}"
        );
        normalize(&mut have);
        assert_eq!((&have, &have_index), (&files, &index), "step {n}");
        assert_eq!(env.record().moving, None, "step {n}");
        assert_eq!(env.why(), None, "step {n}");
    }
}

/// An error at any step ends, in that same start, with the folder all old or all new.
#[test]
fn an_error_at_every_step_leaves_the_folder_whole() {
    let (steps, files, index) = uncut();
    let mut rolled_back = 0;
    for n in 1..=steps {
        let (env, v2) = ready();
        let v1 = env.git(&["rev-parse", "main"]);
        let before = snapshot(&env.work());
        let mut at = 0;
        let result = follow_with(env.root(), &env.files(), &v2, &plenty(), &mut |_| {
            at += 1;
            if at == n {
                Err(io::Error::other("no space"))
            } else {
                Ok(())
            }
        });
        // The last step, recording a move that is done, is the only one whose failure is not the move's.
        assert!(result.is_err() || n == steps, "step {n}");
        if env.git(&["rev-parse", "main"]) == v1 {
            rolled_back += 1;
            assert_eq!(snapshot(&env.work()), before, "step {n}");
            assert_eq!(env.why().as_deref(), Some("failed"), "step {n}");
        } else {
            let (mut have, have_index) = state(&env);
            normalize(&mut have);
            assert_eq!((&have, &have_index), (&files, &index), "step {n}");
            assert_eq!(env.why(), None, "step {n}");
        }
        // The next start gets there.
        env.follow(&v2);
        assert_eq!(env.git(&["rev-parse", "main"]), v2, "step {n}");
        assert_eq!(
            env.git(&["status", "--porcelain"]),
            "?? notes.txt",
            "step {n}"
        );
        assert_eq!(env.why(), None, "step {n}");
    }
    assert!(rolled_back > 10);
}

#[test]
fn a_write_that_keeps_failing_gets_one_item_and_is_tried_each_start() {
    let (env, v2) = ready();
    let fail = |env: &Env| {
        // The third staged file: nothing in the folder has been touched yet.
        let index = env.work().join(".git/index");
        let before = std::fs::read(&index).unwrap();
        let mut at = 0;
        let result = follow_with(env.root(), &env.files(), &v2, &plenty(), &mut |_| {
            at += 1;
            if at == 3 {
                Err(io::Error::other("no space"))
            } else {
                Ok(())
            }
        });
        assert!(result.is_err());
        assert_eq!(std::fs::read(&index).unwrap(), before);
    };
    fail(&env);
    assert_eq!(env.why().as_deref(), Some("failed"));
    clear_notice(env.root());
    fail(&env);
    assert_eq!(env.why(), None);
    // A later start that can look finds user work: the version already had its item.
    env.write("keep.txt", "edited\n");
    env.follow(&v2);
    assert_eq!(env.why(), None);
    assert_eq!(env.record().done, Some(v2));
}

/// Cuts a move at the first step after `a.txt` holds the new content.
fn cut_midway(env: &Env, to: &str) {
    let a = env.work().join("a.txt");
    let cut = catch_unwind(AssertUnwindSafe(|| {
        follow_with(env.root(), &env.files(), to, &plenty(), &mut |_| {
            assert!(std::fs::read_to_string(&a).unwrap() == "one\n", "cut");
            Ok(())
        })
    }));
    assert!(cut.is_err());
}

#[test]
fn cut_then_user_edit_rolls_back() {
    let (env, v2) = ready();
    let v1 = env.git(&["rev-parse", "main"]);
    cut_midway(&env, &v2);
    // A file PiDroid had already written, edited before the next start.
    env.write("a.txt", "mine\n");
    env.follow(&v2);
    assert_eq!(env.git(&["rev-parse", "main"]), v1);
    assert_eq!(env.git(&["status", "--porcelain"]), "M a.txt\n?? notes.txt");
    assert_eq!(env.read("a.txt"), "mine\n");
    assert_eq!(env.read("gone.txt"), "gone\n");
    assert_eq!(env.read("d2f/x"), "x\n");
    assert_eq!(env.read("f2d"), "a file\n");
    assert!(!env.work().join("n").exists());
    assert_eq!(env.why().as_deref(), Some("uncommitted"));
    assert_eq!(env.record().moving, None);
}

#[test]
fn cut_then_another_update() {
    let (env, v2) = ready();
    cut_midway(&env, &v2);
    let v3 = env.seed(V3);
    env.follow(&v3);
    assert_eq!(env.git(&["rev-parse", "main"]), v3);
    assert_eq!(env.git(&["status", "--porcelain"]), "?? notes.txt");
    assert_eq!(env.why(), None);
}

/// `follow` with the steps `fail` picks failing.
fn follow_failing(env: &Env, to: &str, mut fail: impl FnMut(usize, Op) -> bool) -> io::Result<()> {
    let mut at = 0;
    follow_with(env.root(), &env.files(), to, &plenty(), &mut |op| {
        at += 1;
        if fail(at, op) {
            Err(io::Error::other("no space"))
        } else {
            Ok(())
        }
    })
}

/// Only the last write, the record of the finished move, fails; then the user commits.
#[test]
fn a_finished_move_that_could_not_be_recorded_is_not_redone_over_later_work() {
    let (steps, ..) = uncut();
    let (env, v2) = ready();
    follow_failing(&env, &v2, |n, _| n == steps).ok();
    assert_eq!(env.git(&["rev-parse", "main"]), v2);
    env.write("a.txt", "mine\n");
    env.git(&["add", "a.txt"]);
    env.git(&["commit", "-q", "-m", "mine"]);
    let mine = state(&env);
    env.follow(&v2);
    assert_eq!(state(&env), mine);
}

/// A move step fails, the rollback succeeds and only its record's write fails.
fn rolled_back_without_a_record() -> (Env, String) {
    let (env, v2) = ready();
    let a = env.work().join("a.txt");
    let (mut failed, mut recorded) = (false, false);
    let result = follow_failing(&env, &v2, |_, op| {
        let moved = std::fs::read_to_string(&a).is_ok_and(|t| t == "two\n");
        if !failed {
            failed = moved;
            return failed;
        }
        // The first write that needs space after the failure is the rollback's record.
        let now = op == Op::Alloc && !recorded;
        recorded |= now;
        now
    });
    assert!(result.is_err() && recorded);
    assert_eq!(env.read("a.txt"), "one\n");
    (env, v2)
}

#[test]
fn a_rolled_back_move_leaves_a_branch_made_at_the_new_version_alone() {
    let (env, v2) = rolled_back_without_a_record();
    env.git(&["checkout", "-q", "-b", "new", &v2]);
    let user = state(&env);
    env.follow(&v2);
    assert_eq!(state(&env), user);
}

/// The branch is still where the move started: what the user wrote there is not undone, even where it is what the new
/// version holds.
#[test]
fn a_rolled_back_move_is_not_rolled_back_again_over_an_edit() {
    let (env, v2) = rolled_back_without_a_record();
    env.write("a.txt", "two\n");
    env.write("gone.txt", "edited\n");
    env.follow(&v2);
    assert_eq!(env.read("a.txt"), "two\n");
    assert_eq!(env.read("gone.txt"), "edited\n");
}

#[test]
fn a_rolled_back_move_leaves_a_commit_on_the_branch_alone() {
    let (env, v2) = rolled_back_without_a_record();
    env.write("a.txt", "two\n");
    env.git(&["add", "a.txt"]);
    env.git(&["commit", "-q", "-m", "mine"]);
    let user = state(&env);
    env.follow(&v2);
    assert_eq!(state(&env), user);
}

/// A move cut midway, after which the user went elsewhere: the folder is theirs.
#[test]
fn a_cut_move_is_dropped_once_head_left_the_branch_or_the_branch_moved() {
    for leave in [
        &["checkout", "-q", "--orphan", "new"][..],
        &["commit", "-q", "--allow-empty", "-m", "mine"],
    ] {
        let (env, v2) = ready();
        cut_midway(&env, &v2);
        env.git(leave);
        let user = state(&env);
        env.follow(&v2);
        assert_eq!(state(&env), user, "{leave:?}");
        assert_eq!(env.record().moving, None, "{leave:?}");
    }
}

/// A full disk after a cut: what the cut move staged is enough to finish it.
#[test]
fn a_cut_move_finishes_with_no_space_to_write_in() {
    let (steps, files, index) = uncut();
    for n in 1..=steps {
        let (env, v2) = ready();
        let cut = catch_unwind(AssertUnwindSafe(|| {
            follow_failing(&env, &v2, |at, _| {
                assert!(at != n, "cut");
                false
            })
        }));
        assert!(cut.is_err(), "step {n}");
        if env.record().moving.is_none() {
            continue;
        }
        follow_failing(&env, &v2, |_, op| op == Op::Alloc).unwrap();
        let (mut have, have_index) = state(&env);
        normalize(&mut have);
        assert_eq!((&have, &have_index), (&files, &index), "step {n}");
        assert_eq!(env.git(&["rev-parse", "main"]), v2, "step {n}");
        // The journal could not be rewritten, so it is gone: nothing is redone later.
        assert_eq!(env.record().moving, None, "step {n}");
    }
}

/// Reading the store or the repository fails for a while: the move is kept, and finished once they can be read.
#[test]
fn a_passing_error_keeps_the_journal() {
    let break_store = |env: &Env| {
        let packs = repo::store_dir(env.root()).join("objects").join("pack");
        let idx: Vec<PathBuf> = std::fs::read_dir(&packs)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "idx"))
            .collect();
        for path in &idx {
            std::fs::rename(path, path.with_extension("away")).unwrap();
            std::fs::create_dir(path).unwrap();
        }
        Box::new(move || {
            for path in &idx {
                std::fs::remove_dir(path).unwrap();
                std::fs::rename(path.with_extension("away"), path).unwrap();
            }
        }) as Box<dyn Fn()>
    };
    let break_copy = |env: &Env| {
        let config = env.work().join(".git/config");
        let text = std::fs::read(&config).unwrap();
        std::fs::write(&config, "[").unwrap();
        Box::new(move || std::fs::write(&config, &text).unwrap()) as Box<dyn Fn()>
    };
    for broken in [&break_store as &dyn Fn(&Env) -> Box<dyn Fn()>, &break_copy] {
        let (env, v2) = ready();
        cut_midway(&env, &v2);
        let mend = broken(&env);
        let _ = follow(env.root(), &env.files(), &v2, &plenty());
        assert!(env.record().moving.is_some());
        mend();
        env.follow(&v2);
        assert_eq!(env.git(&["rev-parse", "main"]), v2);
        assert_eq!(env.git(&["status", "--porcelain"]), "?? notes.txt");
    }
}
