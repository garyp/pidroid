//! Plan 2d Task 5: Settings → Skills. Rust stages what the user reviews (an existing skill
//! directory, or an imported `.zip`/`.skill` archive, read in memory within the caps and never
//! written before Turn on), and Turn on records exactly the reviewed hash: an imported skill's
//! staged bytes are what lands in `/files/skills/<name>`. Delete removes the files and the
//! record entry; on/off changes the record only (Review Focus 3).
//!
//! The archives are built here from code, except `fixtures/skills/internal-comms.skill`: a real
//! `.skill` export of Anthropic's public skills repository (github.com/anthropics/skills at
//! 6e83444, Apache-2.0, its `LICENSE.txt` inside), packed with that repository's own
//! `skills/skill-creator/scripts/package_skill.py` from `skills/internal-comms`.

use crate::common;

use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use common::test_config;
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::ext::snapshot::read_with;
use pidroid_core::skills::{
    ImportReview, SkillKey, SkillRecord, SkillState, Skills, SkillsError, SKILL_RULES,
};
use pidroid_core::ui::api::types::{UiSkill, UiSkillReview};
use pidroid_core::waker::RecordingPlatform;
use serde_json::Value;
use zip::write::SimpleFileOptions;
use zip::CompressionMethod;

async fn within<T>(what: &str, f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(60), f)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within 60 s"))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

/// A data directory's `config/` and `vfs/`, with the built-in skill `a2ui` in `/resources`.
struct Data {
    tmp: tempfile::TempDir,
}

impl Data {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("config")).unwrap();
        std::fs::create_dir_all(tmp.path().join("vfs/files")).unwrap();
        let builtin = tmp.path().join("vfs/resources/skills/a2ui");
        std::fs::create_dir_all(&builtin).unwrap();
        std::fs::write(
            builtin.join("SKILL.md"),
            "---\nname: a2ui\ndescription: Built in.\n---\n",
        )
        .unwrap();
        Self { tmp }
    }
    fn config(&self) -> PathBuf {
        self.tmp.path().join("config")
    }
    fn files(&self) -> PathBuf {
        self.tmp.path().join("vfs/files")
    }
    fn skill(&self, name: &str) -> PathBuf {
        self.files().join("skills").join(name)
    }
    fn skills(&self) -> Arc<Skills> {
        let s = Skills::open(&self.config(), &self.tmp.path().join("vfs")).unwrap();
        s.debug_set_racy_window(Duration::ZERO);
        s
    }
}

/// Every regular file under `dir`, relative path → bytes.
fn tree(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = vec![];
    for e in walkdir::WalkDir::new(dir).sort_by_file_name() {
        let e = e.unwrap();
        if e.file_type().is_file() {
            let rel = e
                .path()
                .strip_prefix(dir)
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned();
            out.push((rel, std::fs::read(e.path()).unwrap()));
        }
    }
    out
}

/// A zip of `entries` (name → bytes; a name ending `/` is a directory), deflated.
fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    zip_with(entries, CompressionMethod::Deflated)
}

fn zip_with(entries: &[(&str, &[u8])], method: CompressionMethod) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(method);
    for (name, bytes) in entries {
        if let Some(dir) = name.strip_suffix('/') {
            w.add_directory(dir, opts).unwrap();
        } else {
            w.start_file(*name, opts).unwrap();
            w.write_all(bytes).unwrap();
        }
    }
    w.finish().unwrap().into_inner()
}

const SKILL_MD: &[u8] =
    b"---\nname: checklist\ndescription: A checklist for trips.\n---\nCheck every item.\n";

fn good_archive() -> Vec<u8> {
    zip_of(&[
        ("checklist/", b""),
        ("checklist/SKILL.md", SKILL_MD),
        ("checklist/references/items.md", b"- passport\n"),
        ("checklist/assets/logo.bin", &[0u8, 0xff, 0x10, 0x80]),
        ("checklist/scripts/pack.py", b"print('pack')\n"),
        ("checklist/scripts/pack.js", b"// runs\n"),
    ])
}

/// Sets every uncompressed size `zip` records for its first entry (local header and central
/// directory) to `size`: a declared size smaller than the data.
fn lie_about_size(mut zip: Vec<u8>, size: u32) -> Vec<u8> {
    let find = |z: &[u8], sig: &[u8; 4]| z.windows(4).position(|w| w == sig).unwrap();
    let local = find(&zip, &[0x50, 0x4b, 0x03, 0x04]);
    zip[local + 22..local + 26].copy_from_slice(&size.to_le_bytes());
    let central = find(&zip, &[0x50, 0x4b, 0x01, 0x02]);
    zip[central + 24..central + 28].copy_from_slice(&size.to_le_bytes());
    zip
}

/// `zip` with every occurrence of `from` (an entry name) replaced by `to`, of the same length.
fn renamed(zip: Vec<u8>, from: &[u8], to: &[u8]) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let mut out = zip.clone();
    let mut n = 0;
    for i in 0..=zip.len() - from.len() {
        if &zip[i..i + from.len()] == from {
            out[i..i + to.len()].copy_from_slice(to);
            n += 1;
        }
    }
    assert_eq!(n, 2, "the local header and the central directory name it");
    out
}

/// A single skill's review (2d): [`Skills::import`] of a skill archive.
fn import_one(skills: &Skills, archive: &[u8]) -> UiSkillReview {
    match skills.import(archive).unwrap() {
        ImportReview::Skill(r) => r,
        ImportReview::Package(p) => panic!("a package: {p:?}"),
    }
}

fn refusal(skills: &Skills, archive: &[u8]) -> String {
    match skills.import(archive) {
        Ok(r) => panic!("imported {r:?}"),
        Err(e) => e.to_string(),
    }
}

#[test]
fn import_refuses_hostile_archives() {
    let data = Data::new();
    let skills = data.skills();
    let md = |name: &str| format!("---\nname: {name}\ndescription: A skill.\n---\nBody.\n");
    let symlink = {
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let opts = SimpleFileOptions::default();
        w.start_file("s/SKILL.md", opts).unwrap();
        w.write_all(md("s").as_bytes()).unwrap();
        w.add_symlink("s/link", "/etc/passwd", opts).unwrap();
        w.finish().unwrap().into_inner()
    };
    // 9 MiB of incompressible bytes, stored.
    let mut noise = vec![0u8; 9 << 20];
    let mut x: u32 = 1;
    for b in noise.iter_mut() {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        *b = x as u8;
    }
    let big = zip_with(
        &[("s/SKILL.md", md("s").as_bytes()), ("s/noise.bin", &noise)],
        CompressionMethod::Stored,
    );
    let mib = vec![0u8; 1 << 20];
    let bomb = zip_of(&[
        ("s/SKILL.md", md("s").as_bytes()),
        ("s/a.bin", &mib),
        ("s/b.bin", &mib),
        ("s/c.bin", &mib),
        ("s/d.bin", &mib),
        ("s/e.bin", &mib),
    ]);
    assert!(bomb.len() < 64 * 1024, "{}", bomb.len());
    let lie = lie_about_size(
        zip_of(&[("s/SKILL.md", md("s").as_bytes()), ("s/x.md", b"x")]),
        10,
    );
    let cases: Vec<(&str, Vec<u8>, &str)> = vec![
        (
            "../x",
            zip_of(&[("s/SKILL.md", md("s").as_bytes()), ("../x", b"x")]),
            "Not a skill: ../x is outside the archive",
        ),
        (
            "/abs",
            // The writer drops a leading `/`, so the name is set in the bytes.
            renamed(
                zip_of(&[("s/SKILL.md", md("s").as_bytes()), ("_abs", b"x")]),
                b"_abs",
                b"/abs",
            ),
            "Not a skill: /abs is outside the archive",
        ),
        ("symlink", symlink, "Not a skill: s/link is a symbolic link"),
        (
            "size lie",
            lie,
            // zip's own check fires first; PiDroid's (`holds more than the 10 bytes it
            // declares`) is the second line.
            "Not a skill: s/SKILL.md: File is larger than its declared uncompressed size",
        ),
        (
            "two top-level directories",
            zip_of(&[
                ("a/SKILL.md", md("a").as_bytes()),
                ("b/SKILL.md", md("b").as_bytes()),
            ]),
            "Not a skill: the archive holds more than one folder (a, b)",
        ),
        (
            "9 MiB",
            big,
            "Not a skill: the archive is 9437",
        ),
        (
            "bomb",
            bomb,
            "Not a skill: s/d.bin: the files reach 4194348 bytes; at most 4194304 in total",
        ),
        (
            "one file past 1 MiB",
            zip_of(&[("s/SKILL.md", md("s").as_bytes()), ("s/a.bin", &vec![0u8; (1 << 20) + 1])]),
            "Not a skill: s/a.bin: 1048577 bytes; a file may have at most 1048576",
        ),
        (
            "missing SKILL.md",
            zip_of(&[("s/README.md", b"no skill")]),
            // Plan 2f: neither a skill nor a Pi package.
            "Not a skill or Pi package: the archive has no SKILL.md or package.json",
        ),
        (
            "invalid name",
            zip_of(&[("s/SKILL.md", md("Bad_Name").as_bytes())]),
            "Not a skill: name contains invalid characters (must be lowercase a-z, 0-9, hyphens only)",
        ),
        (
            "a2ui",
            zip_of(&[("a2ui/SKILL.md", md("a2ui").as_bytes())]),
            "Not a skill: a2ui is the name of a built-in skill",
        ),
        (
            "no description",
            zip_of(&[("s/SKILL.md", b"---\nname: s\n---\nBody.\n")]),
            "Not a skill: SKILL.md has no description",
        ),
        (
            "not a zip",
            b"just text".to_vec(),
            // Plan 2f: neither a skill nor a Pi package.
            "Not a skill or Pi package: not a zip or gzip tar archive",
        ),
    ];
    for (what, archive, want) in cases {
        let got = refusal(&skills, &archive);
        assert!(got.starts_with(want), "{what}: {got}");
    }
    // Nothing was written under /files.
    assert!(tree(&data.files()).is_empty(), "{:?}", tree(&data.files()));
    assert!(!data.files().join("skills").exists());
}

#[test]
fn import_writes_reviewed_bytes() {
    let data = Data::new();
    let skills = data.skills();
    let review = import_one(&skills, &good_archive());
    assert_eq!(review.key, "user/checklist");
    assert_eq!(review.name, "checklist");
    assert_eq!(review.description, "A checklist for trips.");
    assert_eq!(review.skill_md, std::str::from_utf8(SKILL_MD).unwrap());
    assert_eq!(review.skill_md_more_bytes, 0);
    assert!(!review.replaces);
    assert_eq!(review.scripts, 1);
    let files: Vec<(String, i64)> = review
        .files
        .iter()
        .map(|f| (f.path.clone(), f.bytes))
        .collect();
    assert_eq!(
        files,
        vec![
            ("SKILL.md".to_string(), SKILL_MD.len() as i64),
            ("assets/logo.bin".into(), 4),
            ("references/items.md".into(), 11),
            ("scripts/pack.js".into(), 8),
            ("scripts/pack.py".into(), 14),
        ]
    );
    // Staged in memory only.
    assert!(!data.skill("checklist").exists());

    skills.approve_review(&review.id).unwrap();
    let on_disk = tree(&data.skill("checklist"));
    let want: Vec<(String, Vec<u8>)> = vec![
        ("SKILL.md".into(), SKILL_MD.to_vec()),
        ("assets/logo.bin".into(), vec![0, 0xff, 0x10, 0x80]),
        ("references/items.md".into(), b"- passport\n".to_vec()),
        ("scripts/pack.js".into(), b"// runs\n".to_vec()),
        ("scripts/pack.py".into(), b"print('pack')\n".to_vec()),
    ];
    assert_eq!(on_disk, want);
    // No staging directory is left beside it.
    let names: Vec<_> = std::fs::read_dir(data.files().join("skills"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, vec!["checklist"]);
    // The record holds the reviewed hash, which is the hash of the files written.
    let digest = read_with(&data.skill("checklist"), &SKILL_RULES)
        .unwrap()
        .digest();
    assert_eq!(review.hash, hex(&digest));
    let stored: Value =
        serde_json::from_slice(&std::fs::read(data.config().join("skills.json")).unwrap()).unwrap();
    assert_eq!(
        stored["skills"]["user/checklist"],
        serde_json::json!({"hashes": {"user": review.hash}, "on": true})
    );
    assert_eq!(
        skills.state(&SkillKey::User("checklist".into())),
        SkillState::On
    );
    // A review id is used once.
    assert!(skills.approve_review(&review.id).is_err());

    // Importing over it replaces the directory: the old files are gone.
    let v2 = zip_of(&[(
        "SKILL.md",
        b"---\nname: checklist\ndescription: Version two.\n---\nTwo.\n" as &[u8],
    )]);
    let review2 = import_one(&skills, &v2);
    assert!(review2.replaces);
    assert_eq!(review2.description, "Version two.");
    skills.approve_review(&review2.id).unwrap();
    assert_eq!(
        tree(&data.skill("checklist")),
        vec![(
            "SKILL.md".to_string(),
            b"---\nname: checklist\ndescription: Version two.\n---\nTwo.\n".to_vec()
        )]
    );
    let record = SkillRecord::open(&data.config()).unwrap();
    let digest = read_with(&data.skill("checklist"), &SKILL_RULES)
        .unwrap()
        .digest();
    assert_eq!(review2.hash, hex(&digest));
    assert_eq!(
        record.state(&SkillKey::User("checklist".into()), "user", Some(digest)),
        SkillState::On
    );
}

#[test]
fn approve_refuses_change_during_review() {
    let data = Data::new();
    let skills = data.skills();
    let dir = data.skill("notes");
    std::fs::create_dir_all(dir.join("references")).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        "---\nname: notes\ndescription: Notes.\n---\nKeep notes.\n",
    )
    .unwrap();
    std::fs::write(dir.join("references/a.md"), "A").unwrap();
    let key = SkillKey::User("notes".into());

    let review = skills.review(&key).unwrap();
    assert_eq!(review.name, "notes");
    assert!(review.replaces);
    // One byte changes while the user reads.
    std::fs::write(dir.join("references/a.md"), "B").unwrap();
    let err = skills.approve_review(&review.id).unwrap_err();
    assert_eq!(err.to_string(), "Changed while reviewing; review again");
    assert_eq!(skills.state(&key), SkillState::NeedsReview);

    // Reviewed again, it turns on.
    let review = skills.review(&key).unwrap();
    skills.approve_review(&review.id).unwrap();
    assert_eq!(skills.state(&key), SkillState::On);

    // An import whose target appeared meanwhile is refused too, and writes nothing.
    let archive = zip_of(&[(
        "SKILL.md",
        b"---\nname: fresh\ndescription: Fresh.\n---\n" as &[u8],
    )]);
    let review = import_one(&skills, &archive);
    assert!(!review.replaces);
    std::fs::create_dir_all(data.skill("fresh")).unwrap();
    std::fs::write(data.skill("fresh").join("SKILL.md"), "agent's").unwrap();
    let err = skills.approve_review(&review.id).unwrap_err();
    assert!(matches!(err, SkillsError::ChangedWhileReviewing), "{err}");
    assert_eq!(
        std::fs::read(data.skill("fresh").join("SKILL.md")).unwrap(),
        b"agent's"
    );

    // Rust parses the name and description itself (quoted and folded scalars, CRLF, a BOM).
    std::fs::create_dir_all(data.skill("odd")).unwrap();
    std::fs::write(
        data.skill("odd").join("SKILL.md"),
        "\u{feff}---\r\nname: \"odd\"\r\ndescription: >-\r\n  Folded\r\n  text.\r\nlicense: x\r\n---\r\nBody\u{202e}.\r\n",
    )
    .unwrap();
    let review = skills.review(&SkillKey::User("odd".into())).unwrap();
    assert_eq!(review.name, "odd");
    assert_eq!(review.description, "Folded text.");
    // The text is shown as plain text, with card-unsafe characters replaced.
    assert!(
        review.skill_md.ends_with("Body\u{fffd}.\n"),
        "{:?}",
        review.skill_md
    );

    // Extension skills are not reviewed here (yet); unknown keys are refused.
    let ext = SkillKey::Ext {
        extension: "trips".into(),
        skill: "skills/x".into(),
    };
    assert!(skills.review(&ext).is_err());
    assert!(skills.review(&SkillKey::User("missing".into())).is_err());
}

#[test]
fn review_shows_at_most_256_kib_of_skill_md() {
    let data = Data::new();
    let skills = data.skills();
    let mut md = b"---\nname: long\ndescription: Long.\n---\n".to_vec();
    md.extend(std::iter::repeat_n(b'a', 300 * 1024));
    let review = import_one(&skills, &zip_of(&[("long/SKILL.md", &md)]));
    assert_eq!(review.skill_md.len(), 256 * 1024);
    assert_eq!(review.skill_md_more_bytes, (md.len() - 256 * 1024) as i64);
}

#[test]
fn delete_removes_files_and_record() {
    let data = Data::new();
    let skills = data.skills();
    let review = import_one(&skills, &good_archive());
    skills.approve_review(&review.id).unwrap();
    let key = SkillKey::User("checklist".into());
    assert_eq!(skills.state(&key), SkillState::On);
    skills.set_on(&key, false).unwrap();
    assert_eq!(skills.state(&key), SkillState::Off);

    skills.delete(&key).unwrap();
    assert!(!data.skill("checklist").exists());
    let stored: Value =
        serde_json::from_slice(&std::fs::read(data.config().join("skills.json")).unwrap()).unwrap();
    assert_eq!(stored["skills"], serde_json::json!({}));
    // Deleting again is not an error; an extension's skill is never deleted here.
    skills.delete(&key).unwrap();
    let ext = SkillKey::Ext {
        extension: "trips".into(),
        skill: "skills/x".into(),
    };
    assert!(skills.delete(&ext).is_err());
}

#[test]
fn real_skill_export_imports() {
    let data = Data::new();
    let skills = data.skills();
    let archive = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/skills/internal-comms.skill"),
    )
    .unwrap();
    let review = import_one(&skills, &archive);
    assert_eq!(review.name, "internal-comms");
    assert!(review
        .description
        .starts_with("A set of resources to help me write all kinds of internal communications"));
    let paths: Vec<&str> = review.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        paths,
        vec![
            "LICENSE.txt",
            "SKILL.md",
            "examples/3p-updates.md",
            "examples/company-newsletter.md",
            "examples/faq-answers.md",
            "examples/general-comms.md",
        ]
    );
    skills.approve_review(&review.id).unwrap();
    let license =
        std::fs::read_to_string(data.skill("internal-comms").join("LICENSE.txt")).unwrap();
    assert!(license.contains("Apache License"));
    assert_eq!(
        skills.state(&SkillKey::User("internal-comms".into())),
        SkillState::On
    );
}

/// Calls host function `name` of `skills` as the `skills` built-in would.
async fn call(skills: &Arc<Skills>, name: &str, args: Value) -> Result<Value, String> {
    let f = skills.host_fns().remove(name).expect(name);
    let reply = f(pidroid_core::runtime::Message::json(args.to_string())).await?;
    Ok(serde_json::from_str(&reply.json).unwrap())
}

#[tokio::test]
async fn settings_shows_unlisted_problems_and_cap_reasons() {
    let data = Data::new();
    let skills = data.skills();
    // A skill past a cap: its row says which file broke which cap (Task 2 review M3).
    let big = data.skill("big");
    std::fs::create_dir_all(&big).unwrap();
    std::fs::write(
        big.join("SKILL.md"),
        "---\nname: big\ndescription: Big.\n---\n",
    )
    .unwrap();
    std::fs::write(big.join("huge.bin"), vec![0u8; (1 << 20) + 1]).unwrap();
    let mut problems: Vec<Value> = vec![
        "/files/skills/deep/x/SKILL.md: not listed: a skill must be /files/skills/<folder>/SKILL.md".into(),
        "Too many skills\u{202e}; only the first 200 are read\nmore".into(),
    ];
    problems.extend((0..100).map(|i| Value::from(format!("p{i}"))));
    call(
        &skills,
        "ui_skills",
        serde_json::json!({"ext": "skills", "skills": [{
            "name": "big", "description": "Big.", "dir": "/files/skills/big", "source": "user",
            "diagnostics": [], "scripts": 0, "takenBy": null,
        }], "problems": problems}),
    )
    .await
    .unwrap();
    let list = skills.watch().borrow().clone();
    assert_eq!(list[0].state, "too_large");
    assert_eq!(list[0].key, "user/big");
    assert_eq!(
        list[0].diagnostics,
        vec!["huge.bin: 1048577 bytes; a file may have at most 1048576".to_string()]
    );
    let shown = skills.watch_problems().borrow().clone();
    assert_eq!(shown.len(), 32);
    assert_eq!(
        shown[0],
        "/files/skills/deep/x/SKILL.md: not listed: a skill must be /files/skills/<folder>/SKILL.md"
    );
    assert_eq!(
        shown[1],
        "Too many skills\u{fffd}; only the first 200 are read more"
    );
    // A push without problems clears them; a malformed one is refused.
    call(
        &skills,
        "ui_skills",
        serde_json::json!({"ext": "skills", "skills": []}),
    )
    .await
    .unwrap();
    assert!(skills.watch_problems().borrow().is_empty());
    assert!(call(
        &skills,
        "ui_skills",
        serde_json::json!({"ext": "skills", "skills": [], "problems": [1]})
    )
    .await
    .is_err());
}

// --- Over the running app: the frb API's path (staged files, the built-in's refresh) ---

fn row<'a>(list: &'a [UiSkill], dir: &str) -> Option<&'a UiSkill> {
    list.iter().find(|s| s.key == format!("user/{dir}"))
}

async fn settings_until(app: &App, what: &str, f: impl Fn(&[UiSkill]) -> bool) -> Vec<UiSkill> {
    let mut rx = app.watch_skills();
    let res = tokio::time::timeout(Duration::from_secs(30), rx.wait_for(|l| f(l)))
        .await
        .map(|r| r.map(|l| (**l).clone()));
    match res {
        Ok(Ok(l)) => l,
        _ => panic!("{what}: Settings shows {:?}", *app.watch_skills().borrow()),
    }
}

#[tokio::test]
async fn app_import_review_and_name_winner_refresh() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let staging = tmp.path().join("staging");
    std::fs::create_dir_all(&staging).unwrap();
    for dir in ["a", "b"] {
        let d = data.join("vfs/files/skills").join(dir);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("SKILL.md"),
            format!("---\nname: notes\ndescription: Notes from {dir}.\n---\n"),
        )
        .unwrap();
    }
    let mut cfg = AppConfig::new(
        test_config(&data, "http://127.0.0.1:9"),
        RecordingPlatform::new(),
    );
    cfg.attachments_staging = Some(staging.clone());
    let app = App::new(cfg);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    settings_until(&app, "both listed", |l| {
        row(l, "a").is_some() && row(l, "b").is_some()
    })
    .await;

    // Review and turn on both: only skills that are on compete, so b's name is then taken by
    // a. Settings shows it without any request.
    for dir in ["a", "b"] {
        let review: UiSkillReview = app.review_skill(&format!("user/{dir}")).await.unwrap();
        app.approve_skill(&review.id).await.unwrap();
    }
    let l = settings_until(&app, "b taken by a", |l| {
        row(l, "b").is_some_and(|s| s.state == "name_taken")
    })
    .await;
    assert_eq!(row(&l, "a").unwrap().state, "on");
    assert_eq!(
        row(&l, "b").unwrap().state_text,
        "Name taken by your skill notes"
    );
    // Turning a off hands the name to b, again without a request.
    app.set_skill_on("user/a", false).await.unwrap();
    settings_until(&app, "b wins", |l| {
        row(l, "b").is_some_and(|s| s.state == "on")
            && row(l, "a").is_some_and(|s| s.state == "off")
    })
    .await;

    // Import takes only a file directly in the staging directory, and removes it.
    let outside = tmp.path().join("elsewhere.zip");
    std::fs::write(&outside, good_archive()).unwrap();
    assert!(app.import_skill(outside.to_str().unwrap()).await.is_err());
    assert!(outside.exists());
    let staged = staging.join("att123.tmp");
    std::fs::write(&staged, good_archive()).unwrap();
    let import = app.import_skill(staged.to_str().unwrap()).await.unwrap();
    assert!(import.package.is_none());
    let review = import.skill.unwrap();
    assert!(!staged.exists());
    app.approve_skill(&review.id).await.unwrap();
    settings_until(&app, "imported on", |l| {
        row(l, "checklist").is_some_and(|s| s.state == "on")
    })
    .await;

    // A refused archive is removed too, and its reason is the user's text.
    let staged = staging.join("att456.tmp");
    std::fs::write(&staged, b"not a zip").unwrap();
    let err = app
        .import_skill(staged.to_str().unwrap())
        .await
        .unwrap_err();
    assert!(
        err.user_message()
            .starts_with("Not a skill or Pi package: "),
        "{}",
        err.user_message()
    );
    assert!(!staged.exists());

    // Delete removes the row.
    app.delete_skill("user/checklist").await.unwrap();
    settings_until(&app, "deleted", |l| row(l, "checklist").is_none()).await;
    assert!(app.delete_skill("builtin/a2ui").await.is_err());
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn a_staged_file_is_removed_when_no_agent_can_review_it() {
    let tmp = tempfile::tempdir().unwrap();
    let staging = tmp.path().join("staging");
    std::fs::create_dir_all(&staging).unwrap();
    let src = staging.join("att1");
    std::fs::write(&src, good_archive()).unwrap();
    let mut cfg = AppConfig::new(
        test_config(&tmp.path().join("data"), "http://127.0.0.1:9"),
        RecordingPlatform::new(),
    );
    cfg.attachments_staging = Some(staging);
    let app = App::new(cfg);
    let res = app.import_skill(src.to_str().unwrap()).await;
    assert!(res.is_err());
    assert!(!src.exists());
}
