//! Plan 2d Task 2: Rust's review record for skills. Each skill directory gets a content hash
//! over its real files (the extension snapshot's digest, under the skill caps); the record
//! (`<data>/config/skills.json`) holds the hash the user approved and whether the skill is on;
//! `skills_check` answers the `skills` built-in which discovered directories are approved and
//! on; `ui_skills` carries the discovered index to Settings, cleaned and capped.

mod common;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use common::test_config;
use pidroid_core::agent::{Agent, AgentError};
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::export::{self, ExportError, RestoreConfirm};
use pidroid_core::ext::snapshot::{read_with, Rules, EXTENSION_RULES};
use pidroid_core::ext::{read_draft, Snapshot};
use pidroid_core::runtime::Message;
use pidroid_core::skills::{
    hash_dir, SkillKey, SkillRecord, SkillState, Skills, SkillsError, RECORD_VERSION, SKILL_RULES,
};
use pidroid_core::ui::api::types::UiSkill;
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};

/// Test passphrase only.
const PASS: &str = "test-passphrase";

async fn within<T>(what: &str, f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(60), f)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within 60 s"))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

/// A data directory's `config/` and `vfs/`, with `vfs/files/skills/`.
struct Data {
    tmp: tempfile::TempDir,
}

impl Data {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("config")).unwrap();
        std::fs::create_dir_all(tmp.path().join("vfs/files/skills")).unwrap();
        Self { tmp }
    }
    fn config(&self) -> PathBuf {
        self.tmp.path().join("config")
    }
    fn vfs(&self) -> PathBuf {
        self.tmp.path().join("vfs")
    }
    /// `/files/skills/<name>` on disk.
    fn skill(&self, name: &str) -> PathBuf {
        self.tmp.path().join("vfs/files/skills").join(name)
    }
    fn skills(&self) -> Arc<Skills> {
        let s = Skills::open(&self.config(), &self.vfs()).unwrap();
        // Files written by a test are seconds old at most: without this, none is cached.
        s.debug_set_racy_window(Duration::ZERO);
        s
    }
}

/// Writes `files` (relative path → contents) under `dir`.
fn write_files(dir: &Path, files: &[(&str, &[u8])]) {
    for (rel, bytes) in files {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }
}

fn demo_skill(dir: &Path) {
    write_files(
        dir,
        &[
            (
                "SKILL.md",
                b"---\nname: demo\ndescription: A demo skill.\n---\nDo the demo.\n",
            ),
            ("references/a.md", b"Reference A.\n"),
        ],
    );
}

/// Calls host function `name` of `skills` as the `skills` built-in would.
async fn call(skills: &Arc<Skills>, name: &str, args: Value) -> Result<Value, String> {
    let f = skills.host_fns().remove(name).expect(name);
    let reply = f(Message::json(args.to_string())).await?;
    Ok(serde_json::from_str(&reply.json).unwrap())
}

async fn check(skills: &Arc<Skills>, dirs: &[&str]) -> Value {
    call(
        skills,
        "skills_check",
        json!({"ext": "skills", "dirs": dirs}),
    )
    .await
    .unwrap()
}

/// The one entry `skills_check` gives for `dir`.
async fn check_one(skills: &Arc<Skills>, dir: &str) -> Value {
    let v = check(skills, &[dir]).await;
    let list = v["skills"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{v}");
    list[0].clone()
}

fn user(name: &str) -> SkillKey {
    SkillKey::User(name.into())
}

fn hash_of(entry: &Value) -> [u8; 32] {
    let h = entry["hash"].as_str().expect("a hash");
    let mut out = [0u8; 32];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&h[2 * i..2 * i + 2], 16).unwrap();
    }
    out
}

#[test]
fn record_roundtrip_and_version_refused() {
    let data = Data::new();
    assert_eq!(RECORD_VERSION, 1);
    let mut r = SkillRecord::open(&data.config()).unwrap();
    let h = [7u8; 32];
    assert_eq!(
        r.state(&user("demo"), "user", Some(h)),
        SkillState::NeedsReview
    );
    r.approve(&user("demo"), "user", h).unwrap();
    let ext = SkillKey::Ext {
        extension: "trips".into(),
        skill: "skills/trip-notes".into(),
    };
    r.approve(&ext, "1.0.0", [9u8; 32]).unwrap();
    r.set_on(&ext, false).unwrap();

    let file = data.config().join("skills.json");
    let stored: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(
        stored,
        json!({"version": 1, "skills": {
            "user/demo": {"hashes": {"user": hex(&h)}, "on": true},
            "ext/trips/skills/trip-notes": {"hashes": {"1.0.0": hex(&[9u8; 32])}, "on": false},
        }})
    );
    // No temporary file is left beside it.
    let names: Vec<_> = std::fs::read_dir(data.config())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, vec!["skills.json"]);

    let r = SkillRecord::open(&data.config()).unwrap();
    assert_eq!(r.state(&user("demo"), "user", Some(h)), SkillState::On);
    assert_eq!(
        r.state(&user("demo"), "user", Some([8; 32])),
        SkillState::Changed
    );
    assert_eq!(r.state(&user("demo"), "user", None), SkillState::TooLarge);
    assert_eq!(r.state(&ext, "1.0.0", Some([9; 32])), SkillState::Off);
    assert_eq!(
        r.state(&ext, "2.0.0", Some([9; 32])),
        SkillState::NeedsReview
    );
    assert_eq!(
        r.state(&user("other"), "user", Some(h)),
        SkillState::NeedsReview
    );

    let mut r = r;
    r.forget(&user("demo")).unwrap();
    assert_eq!(
        r.state(&user("demo"), "user", Some(h)),
        SkillState::NeedsReview
    );
    assert!(matches!(
        r.set_on(&user("demo"), true),
        Err(SkillsError::NotFound(_))
    ));

    // Keys parse back to what they display.
    for key in ["user/demo", "ext/trips/skills/trip-notes"] {
        assert_eq!(key.parse::<SkillKey>().unwrap().to_string(), key);
    }
    for bad in [
        "user/",
        "user/a/b",
        "user/..",
        "demo",
        "ext/Trips/x",
        "ext/trips",
        "x/y",
    ] {
        assert!(bad.parse::<SkillKey>().is_err(), "{bad}");
    }

    // Another version is refused with the delete-the-data-directory text (no migration).
    std::fs::write(&file, r#"{"version":2,"skills":{}}"#).unwrap();
    let err = SkillRecord::open(&data.config()).unwrap_err();
    assert_eq!(
        err.to_string(),
        "skills.json version 2 is not supported; delete the data directory"
    );
    // A malformed record is refused too, never replaced silently.
    std::fs::write(
        &file,
        r#"{"version":1,"skills":{"nope":{"hashes":{},"on":true}}}"#,
    )
    .unwrap();
    assert!(SkillRecord::open(&data.config()).is_err());
}

#[test]
fn hash_covers_every_file_and_path() {
    let tmp = tempfile::tempdir().unwrap();
    let base: &[(&str, &[u8])] = &[
        ("SKILL.md", b"---\nname: x\n---\nbody\n"),
        ("references/a.md", b"A"),
        ("assets/logo.bin", &[0xff, 0x00, 0x80]),
    ];
    let a = tmp.path().join("a");
    write_files(&a, base);
    let h = hash_dir(&a).unwrap();
    // The extension snapshot's digest over the same files.
    assert_eq!(h, read_with(&a, &SKILL_RULES).unwrap().digest());

    // The same files created in another order hash the same.
    let b = tmp.path().join("b");
    let mut rev = base.to_vec();
    rev.reverse();
    write_files(&b, &rev);
    assert_eq!(hash_dir(&b).unwrap(), h);

    // Renaming a file, adding an empty one or changing one byte each change it.
    std::fs::rename(b.join("references/a.md"), b.join("references/b.md")).unwrap();
    assert_ne!(hash_dir(&b).unwrap(), h);
    std::fs::rename(b.join("references/b.md"), b.join("references/a.md")).unwrap();
    assert_eq!(hash_dir(&b).unwrap(), h);
    std::fs::write(b.join("empty.md"), b"").unwrap();
    assert_ne!(hash_dir(&b).unwrap(), h);
    std::fs::remove_file(b.join("empty.md")).unwrap();
    std::fs::write(b.join("references/a.md"), b"B").unwrap();
    assert_ne!(hash_dir(&b).unwrap(), h);
    // An empty directory is not content.
    std::fs::write(b.join("references/a.md"), b"A").unwrap();
    std::fs::create_dir_all(b.join("scripts")).unwrap();
    assert_eq!(hash_dir(&b).unwrap(), h);
}

#[tokio::test]
async fn skill_rules_refuse_oversize_and_special_files() {
    assert_eq!(SKILL_RULES.max_files, 256);
    assert_eq!(SKILL_RULES.max_file_bytes, 1024 * 1024);
    assert_eq!(SKILL_RULES.max_total_bytes, 4 * 1024 * 1024);
    assert_eq!(SKILL_RULES.max_depth, 8);
    assert_eq!(SKILL_RULES.file_types, None);
    assert!(!SKILL_RULES.utf8_only);

    let data = Data::new();
    let skills = data.skills();
    let mib = 1024 * 1024;

    // At the caps: 256 files, one of 1 MiB, binary, 8 segments deep: hashed.
    let ok = data.skill("ok");
    demo_skill(&ok);
    for i in 0..252 {
        write_files(&ok, &[(&format!("references/r{i}.md"), b"x")]);
    }
    write_files(&ok, &[("assets/big.bin", &vec![0xfe; mib])]);
    write_files(&ok, &[("a/b/c/d/e/f/g/h.md", b"deep")]);
    let e = check_one(&skills, "/files/skills/ok").await;
    assert_eq!(e["state"], "needs_review", "{e}");
    assert!(e["hash"].is_string());

    let too_large = |name: &'static str| {
        let skills = skills.clone();
        async move {
            let e = check_one(&skills, &format!("/files/skills/{name}")).await;
            assert_eq!(e["state"], "too_large", "{name}: {e}");
            assert_eq!(e["hash"], Value::Null, "{name}");
        }
    };
    // 257 files.
    let many = data.skill("many");
    demo_skill(&many);
    for i in 0..255 {
        write_files(&many, &[(&format!("references/r{i}.md"), b"x")]);
    }
    too_large("many").await;
    // A file of 1 MiB + 1.
    let big = data.skill("big");
    demo_skill(&big);
    write_files(&big, &[("assets/big.bin", &vec![0; mib + 1])]);
    too_large("big").await;
    // Over 4 MiB in all.
    let total = data.skill("total");
    demo_skill(&total);
    for i in 0..4 {
        write_files(&total, &[(&format!("assets/{i}.bin"), &vec![1; mib])]);
    }
    too_large("total").await;
    // Nine segments deep.
    let deep = data.skill("deep");
    demo_skill(&deep);
    write_files(&deep, &[("a/b/c/d/e/f/g/h/i.md", b"x")]);
    too_large("deep").await;
    // A FIFO.
    let fifo = data.skill("fifo");
    demo_skill(&fifo);
    let st = std::process::Command::new("mkfifo")
        .arg(fifo.join("pipe"))
        .status()
        .unwrap();
    assert!(st.success());
    too_large("fifo").await;
    // A symlink.
    let link = data.skill("link");
    demo_skill(&link);
    std::os::unix::fs::symlink("/etc/hostname", link.join("host.md")).unwrap();
    too_large("link").await;
}

#[tokio::test]
async fn check_reports_states() {
    let data = Data::new();
    let skills = data.skills();
    demo_skill(&data.skill("demo"));
    let g0 = check(&skills, &[]).await["generation"].as_u64().unwrap();

    // New: needs review.
    let e = check_one(&skills, "/files/skills/demo").await;
    assert_eq!(
        (e["dir"].as_str(), e["name"].as_str(), e["state"].as_str()),
        (
            Some("/files/skills/demo"),
            Some("demo"),
            Some("needs_review")
        )
    );
    let h = hash_of(&e);
    assert_eq!(h, hash_dir(&data.skill("demo")).unwrap());

    // Approved: on, and the generation moved.
    skills.approve(&user("demo"), "user", h).unwrap();
    let v = check(&skills, &["/files/skills/demo"]).await;
    assert_eq!(v["skills"][0]["state"], "on");
    let g1 = v["generation"].as_u64().unwrap();
    assert!(g1 > g0, "{g0} {g1}");

    // Edited: changed since review.
    std::fs::write(
        data.skill("demo").join("references/a.md"),
        b"Reference A, edited.\n",
    )
    .unwrap();
    let e = check_one(&skills, "/files/skills/demo").await;
    assert_eq!(e["state"], "changed");
    let h2 = hash_of(&e);
    assert_ne!(h2, h);

    // Approved again, then turned off: off.
    skills.approve(&user("demo"), "user", h2).unwrap();
    skills.set_on(&user("demo"), false).unwrap();
    let v = check(&skills, &["/files/skills/demo"]).await;
    assert_eq!(v["skills"][0]["state"], "off");
    assert!(v["generation"].as_u64().unwrap() > g1);

    // A directory that is gone is left out; a repeated one is answered once.
    let v = check(
        &skills,
        &[
            "/files/skills/gone",
            "/files/skills/demo",
            "/files/skills/demo",
        ],
    )
    .await;
    assert_eq!(v["skills"].as_array().unwrap().len(), 1, "{v}");

    // Forgotten (deleted): needs review again.
    skills.forget(&user("demo")).unwrap();
    assert_eq!(
        check_one(&skills, "/files/skills/demo").await["state"],
        "needs_review"
    );
}

/// F4: the hash cache keys on each file's path, size and times, so a rename (same size, same
/// mtime) is seen; an unchanged directory is not hashed again.
#[tokio::test]
async fn check_detects_rename() {
    let data = Data::new();
    let skills = data.skills();
    demo_skill(&data.skill("demo"));
    let h = hash_of(&check_one(&skills, "/files/skills/demo").await);
    skills.approve(&user("demo"), "user", h).unwrap();
    let hashed = skills.debug_hash_count();
    assert_eq!(
        check_one(&skills, "/files/skills/demo").await["state"],
        "on"
    );
    assert_eq!(
        skills.debug_hash_count(),
        hashed,
        "an unchanged dir is cached"
    );

    std::fs::rename(
        data.skill("demo").join("references/a.md"),
        data.skill("demo").join("references/b.md"),
    )
    .unwrap();
    assert_eq!(
        check_one(&skills, "/files/skills/demo").await["state"],
        "changed"
    );
    assert_eq!(skills.debug_hash_count(), hashed + 1);
}

#[tokio::test]
async fn check_refuses_dirs_outside_files_skills() {
    let data = Data::new();
    let skills = data.skills();
    demo_skill(&data.skill("demo"));
    for dir in [
        "/files/skills",
        "/files/skills/",
        "/files/skills/demo/",
        "/files/skills//demo",
        "/files/skills/demo/references",
        "/files/skills/..",
        "/files/skills/.",
        "/files/skills/../skills/demo",
        "/files/other/demo",
        "files/skills/demo",
        "/workspace/skills/demo",
        "/resources/skills/a2ui",
        "/extensions/x/1.0.0/skills/demo",
        "/files/skills/d\u{202e}mo",
    ] {
        let res = call(
            &skills,
            "skills_check",
            json!({"ext": "skills", "dirs": ["/files/skills/demo", dir]}),
        )
        .await;
        assert!(
            matches!(&res, Err(e) if e.starts_with("invalid:")),
            "{dir:?}: {res:?}"
        );
    }
    // Too many at once.
    let dirs: Vec<String> = (0..1000).map(|i| format!("/files/skills/s{i}")).collect();
    let res = call(
        &skills,
        "skills_check",
        json!({"ext": "skills", "dirs": dirs}),
    )
    .await;
    assert!(
        matches!(&res, Err(e) if e.starts_with("LimitExceeded:")),
        "{res:?}"
    );
}

/// F16: only the `skills` built-in calls the skill host functions.
#[tokio::test]
async fn skill_host_fns_refuse_other_callers() {
    let data = Data::new();
    let skills = data.skills();
    for name in ["skills_check", "ui_skills"] {
        for args in [
            json!({"dirs": [], "skills": []}),
            json!({"ext": "extension-install", "dirs": [], "skills": []}),
            json!({"ext": 5, "dirs": [], "skills": []}),
        ] {
            let res = call(&skills, name, args.clone()).await;
            assert!(
                matches!(&res, Err(e) if e.starts_with("BadHandle:")),
                "{name} {args}: {res:?}"
            );
        }
    }
}

fn listed(name: &str, description: &str) -> Value {
    json!({
        "name": name,
        "description": description,
        "dir": format!("/files/skills/{name}"),
        "source": "user",
        "diagnostics": [],
        "scripts": 0,
        "takenBy": null,
    })
}

async fn push(skills: &Arc<Skills>, items: Vec<Value>) -> Result<Value, String> {
    call(
        skills,
        "ui_skills",
        json!({"ext": "skills", "skills": items}),
    )
    .await
}

fn ui(skills: &Arc<Skills>) -> Vec<UiSkill> {
    (*skills.watch().borrow()).as_ref().clone()
}

#[tokio::test]
async fn ui_skills_cleaned_and_capped() {
    let data = Data::new();
    let skills = data.skills();
    demo_skill(&data.skill("demo"));
    let long = "y".repeat(2000);
    let mut item = listed("demo", &format!("a\u{202e}b\tc\nd{long}"));
    item["diagnostics"] = json!([format!("warn\u{2066} {}", "z".repeat(400)), "second"]);
    item["scripts"] = json!(2);
    let builtin = json!({
        "name": "a2ui",
        "description": "Render UI.",
        "dir": "/resources/skills/a2ui",
        "source": "builtin",
        "diagnostics": [],
        "scripts": 0,
        "takenBy": null,
    });
    push(&skills, vec![builtin, item]).await.unwrap();
    let list = ui(&skills);
    assert_eq!(list.len(), 2, "{list:?}");
    let b = &list[0];
    assert_eq!(
        (b.name.as_str(), b.source.as_str(), b.source_text.as_str()),
        ("a2ui", "builtin", "Built in")
    );
    assert_eq!((b.state.as_str(), b.state_text.as_str()), ("on", "On"));
    let d = &list[1];
    assert!(!d.description.contains('\u{202e}'), "{:?}", d.description);
    assert!(
        d.description.starts_with("a\u{fffd}b c d"),
        "{:?}",
        d.description
    );
    assert_eq!(d.description.chars().count(), 1024);
    assert_eq!(d.diagnostics.len(), 2);
    assert!(!d.diagnostics[0].contains('\u{2066}'));
    assert_eq!(d.diagnostics[0].chars().count(), 300);
    assert_eq!(d.scripts, 2);
    assert_eq!(
        (d.source.as_str(), d.source_text.as_str()),
        ("user", "Your skill")
    );
    assert_eq!(
        (d.state.as_str(), d.state_text.as_str()),
        ("needs_review", "Needs review")
    );

    // A record change publishes the merged states again.
    let h = hash_dir(&data.skill("demo")).unwrap();
    skills.approve(&user("demo"), "user", h).unwrap();
    assert_eq!(ui(&skills)[1].state, "on");
    std::fs::write(
        data.skill("demo").join("references/a.md"),
        b"edited, longer",
    )
    .unwrap();
    // A push after a file change (the built-in's watch) shows the change.
    push(&skills, vec![listed("demo", "A demo skill.")])
        .await
        .unwrap();
    let d = &ui(&skills)[0];
    assert_eq!(
        (d.state.as_str(), d.state_text.as_str()),
        ("changed", "Changed since review")
    );
    skills.set_on(&user("demo"), false).unwrap();
    push(&skills, vec![listed("demo", "A demo skill.")])
        .await
        .unwrap();
    let mut item = listed("demo", "A demo skill.");
    item["name"] = json!("n".repeat(100));
    push(&skills, vec![item]).await.unwrap();
    assert_eq!(ui(&skills)[0].name.chars().count(), 64);

    // Malformed pushes are refused and change nothing.
    let before = ui(&skills);
    for bad in [
        json!({"ext": "skills", "skills": [{"name": "x"}]}),
        json!({"ext": "skills", "skills": [{
            "name": "x", "description": "", "dir": "/workspace/x", "source": "user",
            "diagnostics": [], "scripts": 0, "takenBy": null}]}),
        json!({"ext": "skills", "skills": [{
            "name": "x", "description": "", "dir": "/files/skills/x", "source": "builtin",
            "diagnostics": [], "scripts": 0, "takenBy": null}]}),
        json!({"ext": "skills", "skills": [{
            "name": "x", "description": "", "dir": "/files/skills/x", "source": "other",
            "diagnostics": [], "scripts": 0, "takenBy": null}]}),
    ] {
        let res = call(&skills, "ui_skills", bad.clone()).await;
        assert!(
            matches!(&res, Err(e) if e.starts_with("BadHandle:")),
            "{bad}: {res:?}"
        );
    }
    // Over 512 KiB of JSON.
    let items: Vec<Value> = (0..200)
        .map(|i| listed(&format!("s{i}"), &"d".repeat(3000)))
        .collect();
    let res = push(&skills, items).await;
    assert!(
        matches!(&res, Err(e) if e.starts_with("LimitExceeded:")),
        "{res:?}"
    );
    assert_eq!(ui(&skills), before);
}

/// F6: `takenBy` (filled by the built-in) gives the `Name taken by …` states.
#[tokio::test]
async fn ui_skills_name_taken() {
    let data = Data::new();
    let skills = data.skills();
    for name in ["a2ui", "mine", "theirs"] {
        demo_skill(&data.skill(name));
    }
    let mut a = listed("a2ui", "x");
    a["takenBy"] = json!({"source": "builtin"});
    let mut b = listed("mine", "x");
    b["takenBy"] = json!({"source": "user", "name": "other\u{202e}"});
    let mut c = listed("theirs", "x");
    c["takenBy"] = json!({"source": "extension", "extension": "trips"});
    push(&skills, vec![a, b, c]).await.unwrap();
    let got: Vec<_> = ui(&skills)
        .into_iter()
        .map(|s| (s.state, s.state_text))
        .collect();
    assert_eq!(
        got,
        vec![
            ("name_taken".into(), "Name taken by a built-in skill".into()),
            (
                "name_taken".into(),
                "Name taken by your skill other\u{fffd}".into()
            ),
            ("name_taken".into(), "Name taken by extension trips".into()),
        ]
    );
}

/// F2: a skill directory is written with the skill rules (8 levels) and replaces an existing
/// one by sibling-and-swap, leaving nothing beside it.
#[test]
fn add_replaces_existing_skill() {
    let data = Data::new();
    let dir = data.skill("demo");
    demo_skill(&dir);
    write_files(&dir, &[("old-only.md", b"old")]);
    // A user's own directories named like temporaries are never touched.
    for name in ["demo.old", "demo.tmp"] {
        write_files(&data.skill(name), &[("SKILL.md", b"mine")]);
    }
    let mut snap = Snapshot::default();
    snap.files
        .insert("SKILL.md".into(), b"---\nname: demo\n---\nnew\n".to_vec());
    snap.files
        .insert("a/b/c/d/e/f/g/h.bin".into(), vec![0xff, 0xfe]);
    snap.replace_at(&dir, &SKILL_RULES).unwrap();
    assert_eq!(read_with(&dir, &SKILL_RULES).unwrap(), snap);
    let left = || {
        let mut l: Vec<_> = std::fs::read_dir(dir.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        l.sort();
        l
    };
    assert_eq!(left(), vec!["demo", "demo.old", "demo.tmp"]);
    for name in ["demo.old", "demo.tmp"] {
        assert_eq!(
            std::fs::read(data.skill(name).join("SKILL.md")).unwrap(),
            b"mine"
        );
    }
    // A crash between the two renames left the old copy aside and `demo` gone: the next
    // replace puts it back first, then replaces it, leaving nothing aside.
    std::fs::rename(&dir, data.skill(".pidroid-old-demo")).unwrap();
    snap.replace_at(&dir, &SKILL_RULES).unwrap();
    assert_eq!(read_with(&dir, &SKILL_RULES).unwrap(), snap);
    assert_eq!(left(), vec!["demo", "demo.old", "demo.tmp"]);
    // Into a directory that does not exist yet.
    let fresh = data.skill("fresh");
    snap.replace_at(&fresh, &SKILL_RULES).unwrap();
    assert_eq!(read_with(&fresh, &SKILL_RULES).unwrap(), snap);
    // The extension rules still refuse 8 levels, before anything is written.
    let ext = data.tmp.path().join("ext");
    assert!(snap.write_to(&ext, &EXTENSION_RULES).is_err());
    assert!(!ext.exists());
    // A path outside the rules is refused before anything is replaced.
    let mut bad = snap.clone();
    bad.files.insert("../escape.md".into(), b"x".to_vec());
    assert!(bad.replace_at(&dir, &SKILL_RULES).is_err());
    assert_eq!(read_with(&dir, &SKILL_RULES).unwrap(), snap);
}

/// Task 2 and F1: extensions read through `read_with(EXTENSION_RULES)` exactly as before, and
/// a snapshot's digest (each file `path \0 len(u64 big-endian) bytes`) is unchanged, so no
/// installed extension's pin moves.
#[test]
fn extension_snapshot_rules_unchanged() {
    let r: Rules = EXTENSION_RULES;
    assert_eq!(
        (
            r.max_files,
            r.max_file_bytes,
            r.max_total_bytes,
            r.max_depth
        ),
        (128, 512 * 1024, 2 * 1024 * 1024, 6)
    );
    assert_eq!(
        r.file_types,
        Some(&[".ts", ".js", ".mjs", ".json", ".md", ".txt"][..])
    );
    assert!(r.utf8_only);
    let greeter = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ext/greeter");
    assert_eq!(
        read_with(&greeter, &EXTENSION_RULES).unwrap(),
        read_draft(&greeter).unwrap()
    );
    let mut snap = Snapshot::default();
    snap.files
        .insert("index.ts".into(), b"export {};\n".to_vec());
    snap.files.insert("lib/a.md".into(), b"# A\n".to_vec());
    assert_eq!(
        hex(&snap.digest()),
        "9a288e6064a95e14f39030df097013a55d07448be27ca9211267fdbf841f0b66"
    );
    // The extension rules still refuse what the skill rules allow.
    let tmp = tempfile::tempdir().unwrap();
    write_files(tmp.path(), &[("logo.png", &[0x89, 0x50])]);
    assert!(read_with(tmp.path(), &EXTENSION_RULES).is_err());
    assert!(read_with(tmp.path(), &SKILL_RULES).is_ok());
}

// --- Export and restore (F3) ---

fn decrypt(archive: &Path) -> Vec<u8> {
    let bytes = std::fs::read(archive).unwrap();
    let d = age::Decryptor::new(&bytes[..]).unwrap();
    let id = age::scrypt::Identity::new(PASS.to_string().into());
    let mut r = d
        .decrypt(std::iter::once(&id as &dyn age::Identity))
        .unwrap();
    let mut out = vec![];
    r.read_to_end(&mut out).unwrap();
    out
}

fn encrypt(tar: &[u8], out: &Path) {
    let mut r = age::scrypt::Recipient::new(PASS.to_string().into());
    r.set_work_factor(10);
    let e = age::Encryptor::with_recipients(std::iter::once(&r as &dyn age::Recipient)).unwrap();
    let mut w = e.wrap_output(std::fs::File::create(out).unwrap()).unwrap();
    std::io::Write::write_all(&mut w, tar).unwrap();
    w.finish().unwrap();
}

/// The archive's regular files: path → contents.
fn archived(archive: &Path) -> Vec<(String, Vec<u8>)> {
    let tar = decrypt(archive);
    let mut a = tar::Archive::new(&tar[..]);
    a.entries()
        .unwrap()
        .filter_map(|e| {
            let mut e = e.unwrap();
            if e.header().entry_type() != tar::EntryType::Regular {
                return None;
            }
            let path = e.path().unwrap().to_string_lossy().into_owned();
            let mut data = vec![];
            e.read_to_end(&mut data).unwrap();
            Some((path, data))
        })
        .collect()
}

/// Re-encrypts `src` to `out` with `config/skills.json`'s contents replaced by `json`.
fn with_record(src: &Path, out: &Path, json: &[u8]) {
    let tar = decrypt(src);
    let mut a = tar::Archive::new(&tar[..]);
    let mut b = tar::Builder::new(Vec::new());
    for e in a.entries().unwrap() {
        let mut e = e.unwrap();
        let path = e.path().unwrap().to_string_lossy().into_owned();
        let mut data = vec![];
        e.read_to_end(&mut data).unwrap();
        if path == "config/skills.json" {
            data = json.to_vec();
        }
        let mut h = e.header().clone();
        h.set_size(data.len() as u64);
        h.set_cksum();
        b.append(&h, &data[..]).unwrap();
    }
    encrypt(&b.into_inner().unwrap(), out);
}

fn restore(root: &Path, archive: &Path) -> Result<export::RestoreSummary, ExportError> {
    use sha2::Digest;
    let digest = hex(&sha2::Sha256::digest(std::fs::read(archive).unwrap()));
    export::restore(root, archive, PASS, RestoreConfirm::Digest(digest))
}

/// A data directory with an approved user skill `demo`, exported to `<tmp>/out.age`.
async fn exported() -> (tempfile::TempDir, [u8; 32]) {
    export::debug_set_work_factor(Some(10));
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let agent = within(
        "start",
        Agent::start(test_config(&root, "http://127.0.0.1:9")),
    )
    .await
    .unwrap();
    let dir = root.join("vfs/files/skills/demo");
    demo_skill(&dir);
    let h = hash_dir(&dir).unwrap();
    agent.skills().approve(&user("demo"), "user", h).unwrap();
    within("export", agent.export(&tmp.path().join("out.age"), PASS))
        .await
        .unwrap();
    within("close", agent.close()).await.unwrap();
    (tmp, h)
}

#[tokio::test]
async fn skills_config_exported_and_restored() {
    let (tmp, h) = exported().await;
    let out = tmp.path().join("out.age");
    let record = std::fs::read(tmp.path().join("data/config/skills.json")).unwrap();
    let files = archived(&out);
    assert!(
        files.contains(&("config/skills.json".to_string(), record.clone())),
        "{:?}",
        files.iter().map(|f| &f.0).collect::<Vec<_>>()
    );

    let dest = tmp.path().join("restored");
    restore(&dest, &out).unwrap();
    assert_eq!(
        std::fs::read(dest.join("config/skills.json")).unwrap(),
        record
    );
    let r = SkillRecord::open(&dest.join("config")).unwrap();
    assert_eq!(r.state(&user("demo"), "user", Some(h)), SkillState::On);

    // An archive whose record is another version, malformed or over the cap is refused, and
    // the data directory is unchanged.
    let before = std::fs::read(dest.join("config/skills.json")).unwrap();
    for (what, json) in [
        ("version 2", br#"{"version":2,"skills":{}}"#.to_vec()),
        ("malformed", b"{".to_vec()),
        ("over the cap", vec![b' '; 1024 * 1024 + 1]),
    ] {
        let bad = tmp.path().join("bad.age");
        with_record(&out, &bad, &json);
        let res = restore(&dest, &bad);
        assert!(
            matches!(
                &res,
                Err(ExportError::Corrupt(_) | ExportError::UnsafeArchive(_))
            ),
            "{what}: {:?}",
            res.as_ref().map(|_| ())
        );
        assert_eq!(
            std::fs::read(dest.join("config/skills.json")).unwrap(),
            before,
            "{what}"
        );
    }
}

/// F3/F18: a restore brings the record with the files, so a restored skill is in the state
/// its record gives against its restored files: approved and unchanged is on; changed since
/// is not.
#[tokio::test]
async fn restored_skill_state() {
    let (tmp, _) = exported().await;
    let dest = tmp.path().join("restored");
    restore(&dest, &tmp.path().join("out.age")).unwrap();
    let skills = Skills::open(&dest.join("config"), &dest.join("vfs")).unwrap();
    assert_eq!(
        check_one(&skills, "/files/skills/demo").await["state"],
        "on"
    );
    std::fs::write(
        dest.join("vfs/files/skills/demo/references/a.md"),
        b"tampered after the restore",
    )
    .unwrap();
    assert_eq!(
        check_one(&skills, "/files/skills/demo").await["state"],
        "changed"
    );
}

// --- The agent and the App (F7, F8) ---

/// The agent registers both host functions; `ui_skills` reaches `App::watch_skills`; the test
/// hook approves a skill's current files and the record generation `skills_check` returns
/// moves. Another record version fails the start with the delete text.
#[tokio::test]
async fn app_publishes_skills_and_test_hook_approves() {
    let dir = tempfile::tempdir().unwrap();
    demo_skill(&dir.path().join("vfs/files/skills/demo"));
    let app = App::new(AppConfig::new(
        test_config(dir.path(), "http://127.0.0.1:9"),
        RecordingPlatform::new(),
    ));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let host = |name: &'static str, args: Value| {
        let app = app.clone();
        async move {
            app.with_agent(async |a| {
                a.debug_host_call(name, Message::json(args.to_string()))
                    .await
                    .map(|m| serde_json::from_str::<Value>(&m.json).unwrap())
            })
            .await
            .unwrap()
        }
    };
    let g0 = host("skills_check", json!({"ext": "skills", "dirs": []}))
        .await
        .unwrap()["generation"]
        .as_u64()
        .unwrap();
    host(
        "ui_skills",
        json!({"ext": "skills", "skills": [listed("demo", "A demo skill.")]}),
    )
    .await
    .unwrap();
    let mut rx = app.watch_skills();
    let first = within("listed", rx.wait_for(|l| l.len() == 1))
        .await
        .unwrap()
        .clone();
    assert_eq!(first[0].state, "needs_review");
    assert_eq!(app.skills().await.unwrap(), *first);

    let h = app.debug_approve_skill("user/demo").await.unwrap();
    assert_eq!(
        h,
        hash_dir(&dir.path().join("vfs/files/skills/demo")).unwrap()
    );
    within(
        "on",
        rx.wait_for(|l| l.first().is_some_and(|s| s.state == "on")),
    )
    .await
    .unwrap();
    let v = host(
        "skills_check",
        json!({"ext": "skills", "dirs": ["/files/skills/demo"]}),
    )
    .await
    .unwrap();
    assert_eq!(v["skills"][0]["state"], "on");
    assert!(v["generation"].as_u64().unwrap() > g0);
    assert!(app.debug_approve_skill("user/missing").await.is_err());
    within("shutdown", app.shutdown()).await.unwrap();

    // Another record version: the agent does not start.
    std::fs::write(
        dir.path().join("config/skills.json"),
        r#"{"version":2,"skills":{}}"#,
    )
    .unwrap();
    let res = Agent::start(test_config(dir.path(), "http://127.0.0.1:9")).await;
    match res {
        Err(AgentError::Skills(e)) => assert_eq!(
            e.to_string(),
            "skills.json version 2 is not supported; delete the data directory"
        ),
        Err(e) => panic!("{e}"),
        Ok(_) => panic!("started"),
    }
}
