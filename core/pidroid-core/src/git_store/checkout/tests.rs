use std::os::unix::fs::symlink;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Value};

use super::*;

/// Stops, or has no storage left, from the given call on.
#[derive(Default)]
struct Watcher {
    stop_at: Option<u64>,
    full_at: Option<u64>,
    /// What is free before that.
    free: Option<u64>,
    stops: AtomicU64,
    frees: AtomicU64,
}

impl Watch for Watcher {
    fn stopped(&self) -> bool {
        let n = self.stops.fetch_add(1, Ordering::Relaxed);
        self.stop_at.is_some_and(|at| n >= at)
    }

    fn progress(&self, _: Phase, _: u64, _: Option<u64>) {
        panic!("a single object's progress is not the checkout's");
    }

    fn free_space(&self, _: &Path) -> io::Result<u64> {
        let n = self.frees.fetch_add(1, Ordering::Relaxed);
        Ok(match self.full_at {
            Some(at) if n >= at => 1234,
            _ => self.free.unwrap_or(1 << 40),
        })
    }
}

fn run_git(dir: &Path, args: &[&str], input: &[u8]) -> Vec<u8> {
    let mut child = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn text(out: Vec<u8>) -> String {
    String::from_utf8(out).unwrap().trim_end().to_owned()
}

fn init() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    run_git(dir.path(), &["init", "-q"], b"");
    dir
}

fn blob(dir: &Path, data: &[u8]) -> String {
    text(run_git(dir, &["hash-object", "-w", "--stdin"], data))
}

/// A commit of `files`. A content that starts with `x:` is an executable's, `link:` a link's target, and `sub` is a
/// submodule.
fn commit(dir: &Path, files: &[(&str, &str)]) -> Oid {
    let mut list = String::new();
    for (path, content) in files {
        let (mode, id) = if *content == "sub" {
            ("160000", "1".repeat(40))
        } else if let Some(content) = content.strip_prefix("x:") {
            ("100755", blob(dir, content.as_bytes()))
        } else if let Some(target) = content.strip_prefix("link:") {
            ("120000", blob(dir, target.as_bytes()))
        } else {
            ("100644", blob(dir, content.as_bytes()))
        };
        list += &format!("{mode} {id}\t{path}\n");
    }
    let index = tempfile::tempdir_in(dir.join(".git")).unwrap();
    let index = format!("GIT_INDEX_FILE={}", index.path().join("i").display());
    let env = |args: &[&str], input: &[u8]| {
        let mut all = vec!["-c", "alias.with=!env \"$@\" #", "with", &index, "git"];
        all.extend(args);
        text(run_git(dir, &all, input))
    };
    env(&["update-index", "--add", "--index-info"], list.as_bytes());
    let tree = env(&["write-tree", "--missing-ok"], b"");
    id(&run_git(dir, &["commit-tree", "-m", "c", &tree], b""))
}

fn id(hex: &[u8]) -> Oid {
    Oid::from_hex(hex.trim_ascii()).unwrap()
}

fn options() -> Options {
    Options {
        may_remove: true,
        ..Options::default()
    }
}

fn force() -> Options {
    Options {
        force: true,
        ..options()
    }
}

fn run(dir: &Path, commit: Oid, options: &Options) -> Result<Outcome> {
    run_watched(dir, commit, options, &Watcher::default())
}

fn run_watched(dir: &Path, commit: Oid, options: &Options, watch: &Watcher) -> Result<Outcome> {
    checkout(
        &dir.join(".git"),
        dir,
        commit,
        options,
        watch,
        &|_, _, _| {},
    )
}

/// Every file and folder in the work folder, with the files' contents.
fn files(dir: &Path) -> BTreeMap<String, String> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(base).unwrap().to_string_lossy();
            if name == ".git" {
                continue;
            }
            let content = if path.is_symlink() {
                "a link".to_owned()
            } else if path.is_dir() {
                walk(base, &path, out);
                "a folder".to_owned()
            } else {
                String::from_utf8_lossy(&fs::read(&path).unwrap()).into_owned()
            };
            out.insert(name.into_owned(), content);
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn staged(dir: &Path) -> String {
    text(run_git(dir, &["ls-files", "--stage"], b""))
}

fn write(dir: &Path, path: &str, content: &str) {
    let path = dir.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn node(jobs: &[Value]) -> Vec<Value> {
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/git_checkout.mjs"
    );
    let mut child = Command::new("node")
        .arg(script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("node");
    let input = serde_json::to_vec(jobs).unwrap();
    child.stdin.take().unwrap().write_all(&input).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    serde_json::from_slice(&out.stdout).unwrap()
}

type Files = &'static [(&'static str, &'static str)];

struct Case {
    name: &'static str,
    from: Files,
    to: Files,
    /// What the user does in between.
    edit: fn(&Path),
    force: bool,
    filepaths: Option<&'static [&'static str]>,
    dry_run: bool,
}

const PLAIN: Case = Case {
    name: "",
    from: &[("a", "1"), ("d/b", "2"), ("d/e/c", "3")],
    to: &[("a", "1"), ("d/b", "two"), ("new/x", "x")],
    edit: |_| {},
    force: false,
    filepaths: None,
    dry_run: false,
};

fn unmerged(dir: &Path) {
    let mut list = format!("0 {} 0\ta\n", "0".repeat(40));
    for (stage, content) in ["1", "ours", "theirs"].iter().enumerate() {
        list += &format!(
            "100644 {} {}\ta\n",
            blob(dir, content.as_bytes()),
            stage + 1
        );
    }
    run_git(dir, &["update-index", "--index-info"], list.as_bytes());
}

/// The cases with the same result as isomorphic-git.
fn cases() -> Vec<Case> {
    let remove = |dir: &Path| fs::remove_file(dir.join("d/b")).unwrap();
    vec![
        Case {
            name: "new, changed and deleted",
            ..PLAIN
        },
        Case {
            name: "a changed file",
            edit: |d| write(d, "d/b", "mine"),
            ..PLAIN
        },
        Case {
            name: "a changed file, forced",
            edit: |d| write(d, "d/b", "mine"),
            force: true,
            ..PLAIN
        },
        Case {
            name: "a changed file the commit leaves alone",
            edit: |d| write(d, "a", "mine"),
            ..PLAIN
        },
        Case {
            name: "the same, forced",
            edit: |d| write(d, "a", "mine"),
            force: true,
            ..PLAIN
        },
        Case {
            name: "a changed file the commit deletes",
            edit: |d| write(d, "d/e/c", "mine"),
            ..PLAIN
        },
        Case {
            name: "the same, forced ",
            edit: |d| write(d, "d/e/c", "mine"),
            force: true,
            ..PLAIN
        },
        Case {
            name: "a file with the wanted contents already",
            edit: |d| write(d, "d/b", "two"),
            ..PLAIN
        },
        Case {
            name: "a deleted file the commit changes",
            edit: remove,
            ..PLAIN
        },
        Case {
            name: "a deleted file the commit leaves alone",
            edit: |d| fs::remove_file(d.join("a")).unwrap(),
            ..PLAIN
        },
        Case {
            name: "the same, forced  ",
            edit: |d| fs::remove_file(d.join("a")).unwrap(),
            force: true,
            ..PLAIN
        },
        Case {
            name: "an untracked file in the way",
            edit: |d| write(d, "new/x", "mine"),
            ..PLAIN
        },
        Case {
            name: "an untracked file in the way, forced",
            edit: |d| write(d, "new/x", "mine"),
            force: true,
            ..PLAIN
        },
        Case {
            name: "an untracked file that is the same",
            edit: |d| write(d, "new/x", "x"),
            ..PLAIN
        },
        Case {
            name: "an untracked file beside",
            edit: |d| write(d, "d/e/mine", "mine"),
            ..PLAIN
        },
        Case {
            name: "a file in the way of a folder",
            edit: |d| write(d, "new", "mine"),
            ..PLAIN
        },
        Case {
            name: "a folder in the way of a file",
            to: &[("a", "1"), ("new", "x")],
            edit: |d| write(d, "new/x", "mine"),
            ..PLAIN
        },
        Case {
            name: "dry run",
            dry_run: true,
            ..PLAIN
        },
        Case {
            name: "dry run with a conflict",
            edit: |d| write(d, "d/b", "mine"),
            dry_run: true,
            ..PLAIN
        },
        Case {
            name: "one path",
            filepaths: Some(&["d/b"]),
            ..PLAIN
        },
        Case {
            name: "a folder",
            filepaths: Some(&["d/"]),
            ..PLAIN
        },
        Case {
            name: "an untracked file by name, forced",
            edit: |d| write(d, "d/mine", "mine"),
            filepaths: Some(&["d/mine"]),
            force: true,
            ..PLAIN
        },
        Case {
            name: "file to folder",
            from: &[("p", "1"), ("q", "1")],
            to: &[("p/x", "2"), ("q", "1")],
            ..PLAIN
        },
        Case {
            name: "changed file to folder",
            from: &[("p", "1")],
            to: &[("p/x", "2")],
            edit: |d| write(d, "p", "mine"),
            ..PLAIN
        },
        Case {
            name: "changed file to folder, forced",
            from: &[("p", "1")],
            to: &[("p/x", "2")],
            edit: |d| write(d, "p", "mine"),
            force: true,
            ..PLAIN
        },
        Case {
            name: "folder to file",
            from: &[("p/x", "1"), ("p/y/z", "1")],
            to: &[("p", "2")],
            ..PLAIN
        },
        Case {
            name: "folder with an untracked file to file",
            from: &[("p/x", "1")],
            to: &[("p", "2")],
            edit: |d| write(d, "p/mine", "mine"),
            ..PLAIN
        },
        Case {
            name: "the same, forced   ",
            from: &[("p/x", "1")],
            to: &[("p", "2")],
            edit: |d| write(d, "p/mine", "mine"),
            force: true,
            ..PLAIN
        },
        Case {
            name: "folder with a changed file to file",
            from: &[("p/x", "1")],
            to: &[("p", "2")],
            edit: |d| write(d, "p/x", "mine"),
            ..PLAIN
        },
        Case {
            name: "file to folder, below it selected",
            from: &[("p", "1")],
            to: &[("p/x", "2")],
            filepaths: Some(&["p/x"]),
            force: true,
            ..PLAIN
        },
        Case {
            name: "folder to file, below it selected",
            from: &[("p/x", "1")],
            to: &[("p", "2")],
            filepaths: Some(&["p/x"]),
            force: true,
            ..PLAIN
        },
        Case {
            name: "names around a folder's",
            from: &[("p", "1"), ("p-", "1"), ("p.", "1"), ("p0", "1")],
            to: &[("p/x", "2"), ("p-", "2"), ("p.", "2"), ("p0", "2")],
            ..PLAIN
        },
        Case {
            name: "executable, link and mode",
            from: &[("e", "x:1"), ("m", "1"), ("l", "link:a")],
            to: &[
                ("e", "x:2"),
                ("m", "x:1"),
                ("l", "link:b"),
                ("n", "x:3"),
                ("k", "link:c"),
            ],
            ..PLAIN
        },
        Case {
            name: "a new submodule",
            to: &[("a", "1"), ("s", "sub")],
            ..PLAIN
        },
        Case {
            name: "a submodule that goes",
            from: &[("a", "1"), ("s", "sub")],
            ..PLAIN
        },
        Case {
            name: "a file staged and gone",
            edit: |d| {
                let one = blob(d, b"1");
                run_git(
                    d,
                    &[
                        "update-index",
                        "--add",
                        "--cacheinfo",
                        &format!("100644,{one},gone"),
                    ],
                    b"",
                );
            },
            ..PLAIN
        },
        Case {
            name: "a merge conflict in the changed file",
            to: &[("a", "2")],
            edit: |d| {
                unmerged(d);
                write(d, "a", "<<<")
            },
            ..PLAIN
        },
        Case {
            name: "the same, forced    ",
            to: &[("a", "2")],
            edit: |d| {
                unmerged(d);
                write(d, "a", "<<<")
            },
            force: true,
            ..PLAIN
        },
        Case {
            name: "names in other scripts",
            to: &[("\u{e9}", "1"), ("\u{1f600}", "2"), ("\u{ff5e}", "3")],
            ..PLAIN
        },
    ]
}

/// Every case on two copies of a repository, one checked out by isomorphic-git and one by this.
#[test]
fn the_same_as_isomorphic_git() {
    let cases = cases();
    let mut dirs = Vec::new();
    let mut first = Vec::new();
    for case in &cases {
        let dir = init();
        let (from, to) = (commit(dir.path(), case.from), commit(dir.path(), case.to));
        first.push(json!({"op": "checkout", "dir": dir.path(), "ref": from.to_string()}));
        dirs.push((dir, to));
    }
    assert!(node(&first).iter().all(|r| *r == json!({})));

    let copies = tempfile::tempdir().unwrap();
    let mut jobs = Vec::new();
    for (i, (case, (dir, to))) in cases.iter().zip(&dirs).enumerate() {
        (case.edit)(dir.path());
        let copy = copies.path().join(i.to_string());
        let copied = Command::new("cp")
            .arg("-a")
            .args([dir.path(), &copy])
            .status()
            .unwrap();
        assert!(copied.success());
        jobs.push(json!({
            "op": "checkout", "dir": copy, "ref": to.to_string(), "force": case.force,
            "filepaths": case.filepaths, "dryRun": case.dry_run,
        }));
    }
    // An absent option, not a null one.
    for job in &mut jobs {
        job.as_object_mut().unwrap().retain(|_, v| !v.is_null());
    }
    let theirs = node(&jobs);

    let mut clean = Vec::new();
    for (i, (case, (dir, to))) in cases.iter().zip(&dirs).enumerate() {
        let name = case.name;
        let options = Options {
            force: case.force,
            filepaths: case
                .filepaths
                .map(|f| f.iter().map(|p| p.to_string()).collect()),
            dry_run: case.dry_run,
            ..options()
        };
        let ours = match run(dir.path(), *to, &options) {
            Ok(outcome) => {
                assert!(outcome.skipped.is_empty(), "{name}");
                json!({})
            }
            Err(Failure::Conflicts(paths)) => json!({ "conflicts": paths }),
            Err(e) => panic!("{name}: {e:?}"),
        };
        assert_eq!(ours, theirs[i], "{name}");
        let copy = copies.path().join(i.to_string());
        assert_eq!(files(dir.path()), files(&copy), "{name}");
        assert_eq!(staged(dir.path()), staged(&copy), "{name}");
        if ours == json!({}) && case.filepaths.is_none() && !case.dry_run && case.force {
            clean.push(json!({"op": "status", "dir": dir.path(), "ref": to.to_string()}));
        }
    }
    // What was forced is all there, and isomorphic-git sees it without reading a file.
    for result in node(&clean) {
        assert_eq!(result["read"], 0, "{result}");
        let changed = result["changed"].as_array().unwrap();
        let untracked = |p: &Value| p.as_str().unwrap().contains("mine");
        assert!(changed.iter().all(untracked), "{result}");
    }
}

/// What the module's documentation lists as different.
#[test]
fn where_it_differs() {
    // A forced checkout replaces a file and a folder that changed places.
    let dir = init();
    let d = dir.path();
    let file = commit(d, &[("p", "1")]);
    let folder = commit(d, &[("p/x", "2")]);
    run(d, folder, &options()).unwrap();
    fs::remove_dir_all(d.join("p")).unwrap();
    write(d, "p", "mine");
    assert!(matches!(run(d, file, &options()), Err(Failure::Conflicts(p)) if p == ["p"]));
    run(d, file, &force()).unwrap();
    assert_eq!(files(d)["p"], "1");
    fs::remove_file(d.join("p")).unwrap();
    write(d, "p/mine/y", "mine");
    assert!(matches!(run(d, folder, &options()), Err(Failure::Conflicts(p)) if p == ["p"]));
    run(d, file, &force()).unwrap();
    assert_eq!(
        files(d).into_iter().collect::<Vec<_>>(),
        [("p".into(), "1".into())]
    );

    // An executable with the wanted contents, an empty folder in the way, and a link replaced by a folder.
    let dir = init();
    let d = dir.path();
    let from = commit(d, &[("l", "link:a")]);
    let to = commit(d, &[("e", "x:1"), ("f", "2"), ("l/x", "3")]);
    run(d, from, &options()).unwrap();
    write(d, "e", "1");
    fs::create_dir_all(d.join("f/empty")).unwrap();
    run(d, to, &options()).unwrap();
    assert_eq!(files(d)["f"], "2");
    assert_eq!(
        staged(d)
            .lines()
            .filter(|l| l.starts_with("100755"))
            .count(),
        1
    );

    // A merge conflict whose ancestor is what the commit has.
    let dir = init();
    let d = dir.path();
    let to = commit(d, &[("a", "1")]);
    run(d, to, &options()).unwrap();
    unmerged(d);
    write(d, "a", "<<<");
    assert!(matches!(run(d, to, &options()), Err(Failure::Conflicts(p)) if p == ["a"]));
    write(d, "a", "1");
    run(d, to, &options()).unwrap();
    assert_eq!(staged(d).lines().count(), 1);

    // Only what `filepaths` names loses its index entry.
    let dir = init();
    let d = dir.path();
    let from = commit(d, &[("a", "1"), ("d/x", "1"), ("d/y", "1")]);
    let to = commit(d, &[("a", "1")]);
    run(d, from, &options()).unwrap();
    let one = Options {
        filepaths: Some(vec!["d/x".into()]),
        ..options()
    };
    run(d, to, &one).unwrap();
    assert!(!staged(d).contains("d/x") && staged(d).contains("d/y"));

    // A submodule and a file replace each other, and a submodule's folder may be there already.
    let dir = init();
    let d = dir.path();
    let file = commit(d, &[("s", "1")]);
    let sub = commit(d, &[("s", "sub")]);
    run(d, file, &options()).unwrap();
    run(d, sub, &options()).unwrap();
    assert!(d.join("s").is_dir() && staged(d).starts_with("160000"));
    run(d, file, &options()).unwrap();
    assert_eq!(files(d)["s"], "1");
    fs::remove_file(d.join(".git/index")).unwrap();
    fs::remove_file(d.join("s")).unwrap();
    fs::create_dir(d.join("s")).unwrap();
    run(d, sub, &options()).unwrap();
    assert!(staged(d).starts_with("160000"));
}

/// The bytes of a folder listing with one file.
fn listing(entries: &[(&str, &[u8], Oid)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (mode, name, id) in entries {
        out.extend_from_slice(mode.as_bytes());
        out.push(b' ');
        out.extend_from_slice(name);
        out.push(0);
        out.extend_from_slice(id.as_slice());
    }
    out
}

/// Stores a listing git would refuse.
fn tree(dir: &Path, entries: &[(&str, &[u8], Oid)]) -> Oid {
    let args = ["hash-object", "-w", "-t", "tree", "--literally", "--stdin"];
    id(&run_git(dir, &args, &listing(entries)))
}

#[test]
fn names_that_lead_out_are_refused() {
    let dir = init();
    let d = dir.path();
    fs::create_dir(d.join("w")).unwrap();
    let work = d.join("w");
    let file = id(blob(d, b"evil").as_bytes());
    let checkout = |tree| {
        super::checkout(
            &d.join(".git"),
            &work,
            tree,
            &force(),
            &Watcher::default(),
            &|_, _, _| {},
        )
    };
    for name in ["..", ".", ".git", ".GIT", ".Git", "/etc", "a/b", "../x", ""] {
        let top = tree(d, &[("100644", name.as_bytes(), file)]);
        assert!(matches!(checkout(top), Err(Failure::Bad(_))), "{name}");
        let below = tree(d, &[("40000", b"sub", top)]);
        assert!(
            matches!(checkout(below), Err(Failure::Bad(_))),
            "sub/{name}"
        );
        let folder = tree(
            d,
            &[("40000", name.as_bytes(), tree(d, &[("100644", b"x", file)]))],
        );
        assert!(matches!(checkout(folder), Err(Failure::Bad(_))), "{name}/x");
    }
    // Two entries with one name.
    let twice = tree(
        d,
        &[
            ("100644", b"a", file),
            ("40000", b"a", tree(d, &[("100644", b"x", file)])),
        ],
    );
    assert!(matches!(checkout(twice), Err(Failure::Bad(_))));
    assert_eq!(files(&work), BTreeMap::new());

    // The same in an index, which could otherwise have files outside removed.
    fs::write(d.join("outside"), "evil").unwrap();
    let mut index = gix::index::State::new(gix::hash::Kind::Sha1);
    index.dangerously_push_entry(
        Stat::default(),
        file,
        Flags::empty(),
        Mode::FILE,
        "../outside".into(),
    );
    let mut out = Vec::new();
    let options = gix::index::write::Options::default();
    gix::index::File::from_state(index, "")
        .write_to(&mut out, options)
        .unwrap();
    fs::write(d.join(".git/index"), out).unwrap();
    assert!(matches!(checkout(tree(d, &[])), Err(Failure::Bad(_))));
    assert!(d.join("outside").exists());
}

#[test]
fn a_link_is_never_followed() {
    let dir = init();
    let d = dir.path();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("x"), "1").unwrap();
    let to = commit(d, &[("p/x", "1"), ("q", "1")]);
    symlink(outside.path(), d.join("p")).unwrap();
    symlink(outside.path().join("x"), d.join("q")).unwrap();
    assert!(matches!(run(d, to, &options()), Err(Failure::Conflicts(p)) if p == ["p", "q"]));
    fs::write(outside.path().join("x"), "2").unwrap();
    run(d, to, &force()).unwrap();
    assert_eq!(fs::read(outside.path().join("x")).unwrap(), b"2");
    assert_eq!(files(d)["p/x"], "1");
    assert_eq!(files(d)["q"], "1");
}

#[test]
fn names_that_cannot_be_used_are_skipped() {
    let dir = init();
    let d = dir.path();
    let file = id(blob(d, b"1").as_bytes());
    let long = "n".repeat(256);
    let below = tree(d, &[("100644", b"x", file)]);
    let to = tree(
        d,
        &[
            ("100644", b"bad\xff", file),
            ("100644", b"fine", file),
            ("40000", long.as_bytes(), below),
            ("100644", "turned\u{202e}".as_bytes(), file),
        ],
    );
    let outcome = run(d, to, &options()).unwrap();
    assert_eq!(outcome.written, 1);
    assert_eq!(outcome.skipped.len(), 3, "{:?}", outcome.skipped);
    assert_eq!(files(d).keys().collect::<Vec<_>>(), ["fine"]);
    // A commit made now still has them.
    assert_eq!(text(run_git(d, &["write-tree"], b"")), to.to_string());
}

#[test]
fn a_checkout_that_does_not_fit_changes_nothing() {
    let dir = init();
    let d = dir.path();
    let from = commit(d, &[("a", "1")]);
    let big = "b".repeat(100_000);
    let to = {
        let id = blob(d, big.as_bytes());
        let list = format!("100644 blob {id}\tb\n");
        id_of_tree(d, &list)
    };
    run(d, from, &options()).unwrap();
    let before = (files(d), staged(d));
    let reserve = Limits::default().reserve;
    let watch = Watcher {
        free: Some(reserve + 50_000),
        ..Watcher::default()
    };
    match run_watched(d, to, &options(), &watch) {
        // `a` goes, which gives its block back.
        Err(Failure::Git(Error::Full { needed, free })) => {
            assert_eq!((needed, free), (Some(102_400 - 4096), 50_000));
        }
        r => panic!("{r:?}"),
    }
    assert_eq!((files(d), staged(d)), before);
}

fn id_of_tree(dir: &Path, list: &str) -> Oid {
    id(&run_git(dir, &["mktree"], list.as_bytes()))
}

/// Whatever ends a checkout early leaves the old index, and a forced checkout then completes.
#[test]
fn an_interrupted_checkout_can_be_repeated() {
    let dir = init();
    let d = dir.path();
    let from = commit(d, &[("a", "1"), ("p", "1"), ("q/x", "1"), ("r", "1")]);
    let content = "z".repeat(3 << 20);
    let to = commit(
        d,
        &[
            ("a", "2"),
            ("b", &content),
            ("c", &content),
            ("e", &content),
            ("p/y", "2"),
            ("q", "2"),
        ],
    );
    run(d, from, &options()).unwrap();
    let old = staged(d);
    let mut stopped = 0;
    for stop_at in 0.. {
        let watch = Watcher {
            stop_at: Some(stop_at),
            ..Watcher::default()
        };
        match run_watched(d, to, &force(), &watch) {
            Err(Failure::Git(Error::Stopped)) => stopped += 1,
            Ok(_) => break,
            r => panic!("{r:?}"),
        }
        assert_eq!(staged(d), old);
    }
    assert!(stopped > 30, "{stopped}");
    let done = files(d);
    assert_eq!(done["p/y"], "2");
    assert_eq!(done["q"], "2");
    assert!(!done.contains_key("r"));

    run(d, from, &force()).unwrap();
    let full = Watcher {
        full_at: Some(1),
        ..Watcher::default()
    };
    match run_watched(d, to, &force(), &full) {
        Err(Failure::Git(Error::Full { needed: None, .. })) => {}
        r => panic!("{r:?}"),
    }
    assert_eq!(staged(d), old);
    assert!(!files(d)
        .values()
        .any(|f| f.starts_with('z') && f.len() != content.len()));
    run(d, to, &force()).unwrap();
    assert_eq!(files(d), done);
    assert!(!d.join(".git/index.pidroid").exists());
}

#[test]
fn a_missing_object_is_found_before_anything_changes() {
    let dir = init();
    let d = dir.path();
    let from = commit(d, &[("a", "1")]);
    let gone = blob(d, b"gone");
    let to = commit(d, &[("a", "2"), ("b", "gone")]);
    run(d, from, &options()).unwrap();
    fs::remove_file(d.join(".git/objects").join(&gone[..2]).join(&gone[2..])).unwrap();
    let r = run(d, to, &options());
    assert!(matches!(r, Err(Failure::Git(Error::Missing(id))) if id == gone));
    assert_eq!(files(d)["a"], "1");
}

#[test]
fn removals_are_refused_before_anything_changes() {
    let dir = init();
    let d = dir.path();
    let from = commit(d, &[("a", "1"), ("d/b", "1")]);
    let to = commit(d, &[("a", "2"), ("d/b", "1"), ("d/c", "1")]);
    run(d, from, &options()).unwrap();
    run(d, to, &options()).unwrap();
    let keep = Options::default();
    assert!(matches!(run(d, from, &keep), Err(Failure::Removes)));
    assert_eq!(files(d)["a"], "2");
}

#[test]
fn an_edit_right_after_a_checkout_is_seen() {
    let dir = init();
    let d = dir.path();
    let from = commit(d, &[("a", "1")]);
    let to = commit(d, &[("a", "2")]);
    run(d, from, &options()).unwrap();
    // The same size, and the times the index has, as an edit within one tick of the clock would leave them.
    let written = fs::metadata(d.join("a")).unwrap().modified().unwrap();
    let file =
        fs::write(d.join("a"), "x").and_then(|()| File::options().write(true).open(d.join("a")));
    file.unwrap().set_modified(written).unwrap();
    let index = File::options().write(true).open(d.join(".git/index"));
    index.unwrap().set_modified(written).unwrap();
    assert!(matches!(run(d, to, &options()), Err(Failure::Conflicts(_))));
}

/// A few small listings that stand for more files than any memory holds.
#[test]
fn a_listing_repeated_without_end_is_refused() {
    let dir = init();
    let d = dir.path();
    let file = id(blob(d, b"").as_bytes());
    let names: Vec<String> = (0..100).map(|n| format!("{n:03}")).collect();
    let mut level = tree(
        d,
        &names
            .iter()
            .map(|n| ("100644", n.as_bytes(), file))
            .collect::<Vec<_>>(),
    );
    for _ in 0..5 {
        level = tree(
            d,
            &names
                .iter()
                .map(|n| ("40000", n.as_bytes(), level))
                .collect::<Vec<_>>(),
        );
    }
    assert!(matches!(run(d, level, &options()), Err(Failure::Bad(m)) if m.contains("1000000")));
    assert_eq!(files(d), BTreeMap::new());
}

/// Few enough files, whose long common path takes more memory than there is.
#[test]
fn paths_that_take_too_much_memory_are_refused() {
    let dir = init();
    let d = dir.path();
    let file = id(blob(d, b"").as_bytes());
    let names: Vec<String> = (0..200).map(|n| format!("{n:03}")).collect();
    let mut level = file;
    for mode in ["100644", "40000"] {
        let entries: Vec<_> = names.iter().map(|n| (mode, n.as_bytes(), level)).collect();
        level = tree(d, &entries);
    }
    for _ in 0..15 {
        level = tree(d, &[("40000", &[b'n'; 250], level)]);
    }
    let look = Options {
        dry_run: true,
        ..options()
    };
    assert!(matches!(run(d, level, &look), Err(Failure::Bad(m)) if m.contains("128 MiB")));
}

/// Run alone, in a release build, for its time and memory: `--ignored --nocapture`.
#[test]
#[ignore = "a measurement"]
fn many_files() {
    let dir = init();
    let d = dir.path();
    let mut import = String::from("commit refs/heads/m\ncommitter t <t@t> 0 +0000\ndata 0\n");
    for n in 0..100_000 {
        import += &format!(
            "M 100644 inline d{}/e{}/file{n}\ndata <<E\n{n}\nE\n",
            n % 300,
            n % 7
        );
    }
    run_git(d, &["fast-import", "--quiet"], import.as_bytes());
    drop(import);
    let to = id(&run_git(d, &["rev-parse", "m"], b""));
    let peak = || {
        let status = fs::read_to_string("/proc/self/status").unwrap();
        status
            .lines()
            .find(|l| l.starts_with("VmHWM"))
            .unwrap()
            .to_owned()
    };
    fs::write("/proc/self/clear_refs", "5").unwrap();
    println!("before: {}", peak());
    for what in ["first", "again", "forced"] {
        let options = if what == "forced" { force() } else { options() };
        let start = std::time::Instant::now();
        let outcome = run(d, to, &options).unwrap();
        println!(
            "{what}: {} files, {:?}, {}",
            outcome.written,
            start.elapsed(),
            peak()
        );
    }
}
