//! Plan 2f Task 7: staging a Pi package's review and importing it. Rust selects what the review
//! shows (C0: never a name the user already has; C3: 32 skills, 32 prompts, 2 MiB of review
//! text, 200 templates; C5: 16 MiB of extracted items), cleans every package string, and writes
//! the items one by one with create-only writes (C4: a failure keeps the earlier items; a name
//! that appeared since the review fails that item and leaves the user's files alone).
//!
//! The packages are built here, in memory (`npm pack`'s layout: every entry under `package/`).

use crate::common;

use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use common::test_config;
use flate2::write::GzEncoder;
use flate2::Compression;
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::ext::snapshot::read_with;
use pidroid_core::ext::Snapshot;
use pidroid_core::pi_package::{read_import, Import};
use pidroid_core::skills::{ImportReview, SkillKey, SkillRecord, SkillState, Skills, SKILL_RULES};
use pidroid_core::templates::{user_template_count, write_new_template};
use pidroid_core::ui::api::types::{UiImportResult, UiPackageReview};
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};

// ---------------------------------------------------------------- data and packages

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
    fn prompt(&self, name: &str) -> PathBuf {
        self.files().join("prompts").join(format!("{name}.md"))
    }
    fn skills(&self) -> Arc<Skills> {
        let s = Skills::open(&self.config(), &self.tmp.path().join("vfs")).unwrap();
        s.debug_set_racy_window(Duration::ZERO);
        s
    }
}

fn md(name: &str, description: &str) -> String {
    format!("---\nname: {name}\ndescription: {description}\n---\nUse {name} well.\n")
}

/// `npm pack`'s `.tgz` of `files` (paths below `package/`), with a `package.json` of
/// `@t/pack 1.0.0` unless `files` has one.
fn pack(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut b = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    let mut all: Vec<(String, Vec<u8>)> = Vec::new();
    if !files.iter().any(|(p, _)| *p == "package.json") {
        all.push((
            "package.json".into(),
            br#"{"name":"@t/pack","version":"1.0.0"}"#.to_vec(),
        ));
    }
    all.extend(files.iter().map(|(p, d)| (p.to_string(), d.clone())));
    for (path, data) in all {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        h.set_entry_type(tar::EntryType::Regular);
        b.append_data(&mut h, format!("package/{path}"), &data[..])
            .unwrap();
    }
    b.into_inner().unwrap().finish().unwrap()
}

fn s(text: &str) -> Vec<u8> {
    text.as_bytes().to_vec()
}

fn package(skills: &Skills, archive: &[u8]) -> UiPackageReview {
    match skills.import(archive) {
        Ok(ImportReview::Package(p)) => p,
        Ok(ImportReview::Skill(r)) => panic!("a single skill: {r:?}"),
        Err(e) => panic!("refused: {e}"),
    }
}

fn refusal(skills: &Skills, archive: &[u8]) -> String {
    match skills.import(archive) {
        Ok(r) => panic!("imported {r:?}"),
        Err(e) => e.to_string(),
    }
}

fn skipped(review: &UiPackageReview) -> Vec<(String, String)> {
    review
        .skipped
        .iter()
        .map(|s| (s.item.clone(), s.reason.clone()))
        .collect()
}

fn results(r: &[UiImportResult]) -> Vec<(String, String, Option<String>)> {
    r.iter()
        .map(|r| (r.kind.clone(), r.name.clone(), r.error.clone()))
        .collect()
}

fn ok(kind: &str, name: &str) -> (String, String, Option<String>) {
    (kind.into(), name.into(), None)
}

fn failed(kind: &str, name: &str, why: &str) -> (String, String, Option<String>) {
    (kind.into(), name.into(), Some(why.into()))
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
                .to_string_lossy()
                .into_owned();
            out.push((rel, std::fs::read(e.path()).unwrap()));
        }
    }
    out
}

/// The record's JSON entry for `key`.
fn record_entry(data: &Data, key: &str) -> Option<Value> {
    let bytes = std::fs::read(data.config().join("skills.json")).ok()?;
    let v: Value = serde_json::from_slice(&bytes).unwrap();
    v["skills"].get(key).cloned()
}

/// Incompressible bytes.
fn noise(n: usize) -> Vec<u8> {
    let mut out = vec![0u8; n];
    let mut x: u32 = 0x9e37_79b9;
    for b in out.iter_mut() {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        *b = x as u8;
    }
    out
}

const NOT_SHOWN: &str = "Not shown: the package has more than fits one review";

// ---------------------------------------------------------------- the review

#[test]
fn package_review_lists_items_and_skips() {
    let data = Data::new();
    let skills = data.skills();
    let a_md = md("trip-a", "Plans trip A.");
    let archive = pack(&[
        ("skills/trip-a/SKILL.md", s(&a_md)),
        ("skills/trip-a/notes/list.txt", s("pack light")),
        ("skills/trip-b/SKILL.md", s(&md("trip-b", "Plans trip B."))),
        (
            "skills/bad/SKILL.md",
            s("---\nname: bad\n---\nNo description.\n"),
        ),
        ("prompts/review.md", s("Review $1 carefully.")),
        (
            "prompts/sum.md",
            s("---\ndescription: Sum\n---\nSummarize $@"),
        ),
        ("dist/index.js", s("module.exports = 1;")),
    ]);
    let review = package(&skills, &archive);
    assert!(!review.id.is_empty());
    assert_eq!(review.name, "@t/pack");
    assert_eq!(review.version, "1.0.0");
    assert!(!review.ignored_parts);
    let names: Vec<&str> = review.skills.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["trip-a", "trip-b"]);
    let a = &review.skills[0];
    assert_eq!(a.description, "Plans trip A.");
    assert_eq!(a.skill_md.text, a_md);
    let files: Vec<(&str, i64)> = a.files.iter().map(|f| (f.path.as_str(), f.bytes)).collect();
    assert_eq!(
        files,
        [("SKILL.md", a_md.len() as i64), ("notes/list.txt", 10)]
    );
    let prompts: Vec<(&str, &str)> = review
        .prompts
        .iter()
        .map(|p| (p.name.as_str(), p.text.text.as_str()))
        .collect();
    assert_eq!(
        prompts,
        [
            ("review", "Review $1 carefully."),
            ("sum", "---\ndescription: Sum\n---\nSummarize $@")
        ]
    );
    assert_eq!(
        skipped(&review),
        [("skills/bad".to_string(), "No description".to_string())]
    );
    // Nothing is written by a review.
    assert!(tree(&data.files()).is_empty());
}

#[test]
fn single_skill_zip_keeps_2d_review() {
    let data = Data::new();
    let skills = data.skills();
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    w.start_file("one/SKILL.md", zip::write::SimpleFileOptions::default())
        .unwrap();
    w.write_all(md("one", "One skill.").as_bytes()).unwrap();
    let zip = w.finish().unwrap().into_inner();
    match skills.import(&zip).unwrap() {
        ImportReview::Skill(r) => {
            assert_eq!(r.key, "user/one");
            skills.approve_review(&r.id).unwrap();
        }
        ImportReview::Package(p) => panic!("a package: {p:?}"),
    }
    assert_eq!(skills.state(&SkillKey::User("one".into())), SkillState::On);
    // Neither: the Copy's refusal.
    let got = refusal(&skills, b"just text");
    assert!(
        got.starts_with("Not a skill or Pi package: not a zip or gzip tar archive"),
        "{got}"
    );
    // A single skill's 2d refusal keeps its text.
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    w.start_file("a2ui/SKILL.md", zip::write::SimpleFileOptions::default())
        .unwrap();
    w.write_all(md("a2ui", "Theirs.").as_bytes()).unwrap();
    let zip = w.finish().unwrap().into_inner();
    assert_eq!(
        refusal(&skills, &zip),
        "Not a skill: a2ui is the name of a built-in skill"
    );
}

#[test]
fn existing_items_never_changed() {
    let data = Data::new();
    let skills = data.skills();
    // The user's own skill `mine`, reviewed and on; a prompt of theirs.
    std::fs::create_dir_all(data.skill("mine")).unwrap();
    std::fs::write(data.skill("mine").join("SKILL.md"), md("mine", "Mine.")).unwrap();
    let hash = read_with(&data.skill("mine"), &SKILL_RULES)
        .unwrap()
        .digest();
    skills
        .approve(&SkillKey::User("mine".into()), "user", hash)
        .unwrap();
    std::fs::create_dir_all(data.files().join("prompts")).unwrap();
    std::fs::write(data.prompt("p"), "my prompt").unwrap();
    let before_skill = tree(&data.skill("mine"));
    let before_record = record_entry(&data, "user/mine").unwrap();

    let archive = pack(&[
        ("skills/mine/SKILL.md", s(&md("mine", "Theirs."))),
        ("skills/mine/extra.txt", s("theirs")),
        ("skills/a2ui/SKILL.md", s(&md("a2ui", "Theirs."))),
        ("skills/new-one/SKILL.md", s(&md("new-one", "New."))),
        ("prompts/p.md", s("their prompt")),
        ("prompts/q.md", s("new prompt")),
    ]);
    let review = package(&skills, &archive);
    assert_eq!(
        skipped(&review),
        [
            (
                "skills/a2ui".to_string(),
                "Name taken by a built-in skill".to_string()
            ),
            (
                "skills/mine".to_string(),
                "You already have a skill named mine".to_string()
            ),
            (
                "prompts/p.md".to_string(),
                "You already have a prompt named p".to_string()
            ),
        ]
    );
    let r = skills.approve_package(&review.id).unwrap();
    assert_eq!(results(&r), [ok("skill", "new-one"), ok("prompt", "q")]);
    assert_eq!(tree(&data.skill("mine")), before_skill);
    assert_eq!(record_entry(&data, "user/mine").unwrap(), before_record);
    assert_eq!(std::fs::read(data.prompt("p")).unwrap(), b"my prompt");
    assert!(!data.skill("a2ui").exists());
    assert!(record_entry(&data, "user/a2ui").is_none());
    assert_eq!(std::fs::read(data.prompt("q")).unwrap(), b"new prompt");
}

#[test]
fn recorded_name_counts_as_taken() {
    let data = Data::new();
    let skills = data.skills();
    // An earlier import whose folder the user deleted by hand: its record remains.
    skills
        .approve(&SkillKey::User("gone".into()), "user", [7; 32])
        .unwrap();
    let archive = pack(&[
        ("skills/gone/SKILL.md", s(&md("gone", "Back again."))),
        ("skills/here/SKILL.md", s(&md("here", "Here."))),
    ]);
    let review = package(&skills, &archive);
    assert_eq!(
        skipped(&review),
        [(
            "skills/gone".to_string(),
            "You already have a skill named gone".to_string()
        )]
    );
    assert_eq!(review.skills.len(), 1);
}

#[test]
fn name_appearing_after_review_fails_that_item() {
    let data = Data::new();
    let skills = data.skills();
    let archive = pack(&[
        ("skills/m/SKILL.md", s(&md("m", "M."))),
        ("skills/n/SKILL.md", s(&md("n", "Theirs."))),
        ("prompts/p.md", s("their p")),
        ("prompts/q.md", s("their q")),
    ]);
    let review = package(&skills, &archive);
    assert!(review.skipped.is_empty(), "{:?}", review.skipped);
    // Between the review and Import, the user (or the agent, with their approval) makes `n`
    // and `p`.
    std::fs::create_dir_all(data.skill("n")).unwrap();
    std::fs::write(data.skill("n").join("SKILL.md"), "mine").unwrap();
    std::fs::create_dir_all(data.files().join("prompts")).unwrap();
    std::fs::write(data.prompt("p"), "my p").unwrap();

    let r = skills.approve_package(&review.id).unwrap();
    assert_eq!(
        results(&r),
        [
            ok("skill", "m"),
            failed("skill", "n", "You already have a skill named n"),
            failed("prompt", "p", "You already have a prompt named p"),
            ok("prompt", "q"),
        ]
    );
    assert_eq!(
        tree(&data.skill("n")),
        [("SKILL.md".to_string(), s("mine"))]
    );
    assert_eq!(std::fs::read(data.prompt("p")).unwrap(), b"my p");
    assert!(record_entry(&data, "user/n").is_none());
    assert_eq!(skills.state(&SkillKey::User("m".into())), SkillState::On);
    assert_eq!(std::fs::read(data.prompt("q")).unwrap(), b"their q");
    // No temporary file or folder is left beside them.
    let left: Vec<String> = std::fs::read_dir(data.files().join("prompts"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(left.iter().all(|n| !n.starts_with('.')), "{left:?}");
    let left: Vec<String> = std::fs::read_dir(data.files().join("skills"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(left.iter().all(|n| !n.starts_with('.')), "{left:?}");
    // Used once.
    assert_eq!(
        skills.approve_package(&review.id).unwrap_err().to_string(),
        "This review is no longer open; review again"
    );
}

#[test]
fn create_only_writes_never_replace() {
    let tmp = tempfile::tempdir().unwrap();
    let mut snapshot = Snapshot::default();
    snapshot.files.insert("SKILL.md".into(), s("theirs"));
    // An empty folder, which a plain rename(2) would replace, and a full one.
    let empty = tmp.path().join("empty");
    std::fs::create_dir(&empty).unwrap();
    let e = snapshot.create_at(&empty, &SKILL_RULES).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
    assert!(tree(&empty).is_empty());
    let full = tmp.path().join("full");
    std::fs::create_dir(&full).unwrap();
    std::fs::write(full.join("x"), "mine").unwrap();
    let e = snapshot.create_at(&full, &SKILL_RULES).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(tree(&full), [("x".to_string(), s("mine"))]);
    let fresh = tmp.path().join("fresh");
    snapshot.create_at(&fresh, &SKILL_RULES).unwrap();
    assert_eq!(tree(&fresh), [("SKILL.md".to_string(), s("theirs"))]);
    let names: Vec<String> = std::fs::read_dir(tmp.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(names.iter().all(|n| !n.starts_with('.')), "{names:?}");

    // Templates: created, never replaced; the temporary file is gone either way.
    let files = tmp.path().join("files");
    assert_eq!(user_template_count(&files).unwrap(), 0);
    write_new_template(&files, "t", "one").unwrap();
    let e = write_new_template(&files, "t", "two").unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read(files.join("prompts/t.md")).unwrap(), b"one");
    std::fs::write(files.join("prompts/not a name.md"), "x").unwrap();
    std::fs::write(files.join("prompts/notes.txt"), "x").unwrap();
    std::fs::create_dir(files.join("prompts/dir.md")).unwrap();
    assert_eq!(user_template_count(&files).unwrap(), 1);
    let names: Vec<String> = std::fs::read_dir(files.join("prompts"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(names.iter().all(|n| !n.starts_with('.')), "{names:?}");
    assert!(write_new_template(&files, "../x", "x").is_err());
}

#[test]
fn partial_failure_keeps_earlier_items() {
    let data = Data::new();
    let skills = data.skills();
    let archive = pack(&[
        ("skills/k/SKILL.md", s(&md("k", "K."))),
        ("prompts/p.md", s("p")),
    ]);
    let review = package(&skills, &archive);
    // `/files/prompts` becomes a regular file before Import.
    std::fs::write(data.files().join("prompts"), "a file").unwrap();
    let r = skills.approve_package(&review.id).unwrap();
    assert_eq!(r.len(), 2);
    assert_eq!(results(&r)[0], ok("skill", "k"));
    assert_eq!((r[1].kind.as_str(), r[1].name.as_str()), ("prompt", "p"));
    assert!(r[1].error.is_some());
    assert_eq!(skills.state(&SkillKey::User("k".into())), SkillState::On);
    assert_eq!(
        std::fs::read(data.files().join("prompts")).unwrap(),
        b"a file"
    );
}

#[test]
fn imported_skills_on_and_reviewed() {
    let data = Data::new();
    let skills = data.skills();
    let archive = pack(&[
        ("skills/k/SKILL.md", s(&md("k", "K."))),
        ("skills/k/scripts/run.js", s("export default 1;")),
    ]);
    let Import::Package(read) = read_import(&archive).unwrap() else {
        panic!("a package")
    };
    let staged_hash = read.skills[0].snapshot.digest();
    let review = package(&skills, &archive);
    let r = skills.approve_package(&review.id).unwrap();
    assert_eq!(results(&r), [ok("skill", "k")]);
    let written = read_with(&data.skill("k"), &SKILL_RULES).unwrap();
    assert_eq!(written.digest(), staged_hash);
    let key = SkillKey::User("k".into());
    let record = SkillRecord::open(&data.config()).unwrap();
    assert_eq!(
        record.state(&key, "user", Some(staged_hash)),
        SkillState::On
    );
    assert_eq!(skills.state(&key), SkillState::On);
}

// ---------------------------------------------------------------- package caps (C3, C5)

#[test]
fn limit_33rd_skill_not_shown() {
    let data = Data::new();
    let skills = data.skills();
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for i in 0..33 {
        let name = format!("s{i:02}");
        files.push((format!("skills/{name}/SKILL.md"), s(&md(&name, "S."))));
        files.push((format!("prompts/p{i:02}.md"), s("p")));
    }
    let refs: Vec<(&str, Vec<u8>)> = files.iter().map(|(p, d)| (p.as_str(), d.clone())).collect();
    let review = package(&skills, &pack(&refs));
    assert_eq!(review.skills.len(), 32);
    assert_eq!(review.prompts.len(), 32);
    assert_eq!(
        skipped(&review),
        [
            ("skills/s32".to_string(), NOT_SHOWN.to_string()),
            ("prompts/p32.md".to_string(), NOT_SHOWN.to_string()),
        ]
    );
}

#[test]
fn review_text_cap_2_mib() {
    let data = Data::new();
    let skills = data.skills();
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for i in 0..9 {
        let name = format!("big{i}");
        let mut text = md(&name, "Big.");
        text.push_str(&"x".repeat(250 * 1024 - text.len()));
        files.push((format!("skills/{name}/SKILL.md"), s(&text)));
    }
    files.push(("prompts/small.md".into(), s("small")));
    let refs: Vec<(&str, Vec<u8>)> = files.iter().map(|(p, d)| (p.as_str(), d.clone())).collect();
    let review = package(&skills, &pack(&refs));
    assert_eq!(review.skills.len(), 8);
    assert!(review.skills.iter().all(|s| s.skill_md.more));
    // Items are taken in path order until the limit is hit; the rest are not shown.
    assert_eq!(
        skipped(&review),
        [
            ("skills/big8".to_string(), NOT_SHOWN.to_string()),
            ("prompts/small.md".to_string(), NOT_SHOWN.to_string()),
        ]
    );
}

#[test]
fn template_cap_200() {
    let data = Data::new();
    let skills = data.skills();
    std::fs::create_dir_all(data.files().join("prompts")).unwrap();
    for i in 0..198 {
        std::fs::write(data.prompt(&format!("t{i:03}")), "t").unwrap();
    }
    let review = package(
        &skills,
        &pack(&[
            ("prompts/a.md", s("a")),
            ("prompts/b.md", s("b")),
            ("prompts/c.md", s("c")),
        ]),
    );
    assert_eq!(review.prompts.len(), 2);
    assert_eq!(
        skipped(&review),
        [(
            "prompts/c.md".to_string(),
            "You have 200 prompts; delete some to import more".to_string()
        )]
    );
}

#[test]
fn refuses_over_16_mib_extracted() {
    let data = Data::new();
    let skills = data.skills();
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for i in 0..5 {
        let name = format!("heavy{i}");
        files.push((format!("skills/{name}/SKILL.md"), s(&md(&name, "Heavy."))));
        for f in 0..4 {
            files.push((format!("skills/{name}/f{f}.bin"), vec![b'z'; 900 * 1024]));
        }
    }
    let refs: Vec<(&str, Vec<u8>)> = files.iter().map(|(p, d)| (p.as_str(), d.clone())).collect();
    assert_eq!(
        refusal(&skills, &pack(&refs)),
        "The package is over 16 MiB of skills and prompts"
    );
    // Four of them fit.
    let refs: Vec<(&str, Vec<u8>)> = files[..20]
        .iter()
        .map(|(p, d)| (p.as_str(), d.clone()))
        .collect();
    assert_eq!(package(&skills, &pack(&refs)).skills.len(), 4);
}

#[test]
fn refuses_when_all_skipped() {
    let data = Data::new();
    let skills = data.skills();
    std::fs::create_dir_all(data.files().join("prompts")).unwrap();
    std::fs::write(data.prompt("p"), "mine").unwrap();
    let nothing = "This package has no skills or prompts PiDroid can import.";
    assert_eq!(
        refusal(
            &skills,
            &pack(&[
                ("skills/a2ui/SKILL.md", s(&md("a2ui", "Theirs."))),
                ("prompts/p.md", s("theirs")),
            ])
        ),
        nothing
    );
    assert_eq!(
        refusal(
            &skills,
            &pack(&[("skills/bad/SKILL.md", s("---\nname: bad\n---\n"))])
        ),
        nothing
    );
    assert_eq!(refusal(&skills, &pack(&[("README.md", s("hi"))])), nothing);
}

#[test]
fn review_text_cleaned() {
    let data = Data::new();
    let skills = data.skills();
    let rlo = '\u{202E}';
    let long = "y".repeat(400);
    let manifest = json!({
        "name": "@t/pack",
        "version": "1.0.0",
        "pi": {
            "skills": ["skills", format!("nope{rlo}"), long],
            "prompts": ["prompts"],
        }
    });
    let archive = pack(&[
        ("package.json", s(&manifest.to_string())),
        (
            "skills/clean/SKILL.md",
            s(&format!(
                "---\nname: clean\ndescription: Safe{rlo}gnp.exe\n---\nBody {rlo} here.\n"
            )),
        ),
        (
            &format!("skills/x{rlo}y/SKILL.md"),
            s("---\nname: x-y\n---\nNo description.\n"),
        ),
        ("skills/z/SKILL.md", s(&md("z", "Z."))),
        (&format!("skills/z/bad{rlo}.txt"), s("x")),
        ("prompts/p.md", s(&format!("Prompt {rlo} text"))),
    ]);
    let review = package(&skills, &archive);
    let all: Vec<String> = review
        .skills
        .iter()
        .flat_map(|s| {
            [
                s.name.clone(),
                s.description.clone(),
                s.skill_md.text.clone(),
            ]
        })
        .chain(
            review
                .prompts
                .iter()
                .flat_map(|p| [p.name.clone(), p.text.text.clone()]),
        )
        .chain(
            review
                .skipped
                .iter()
                .flat_map(|s| [s.item.clone(), s.reason.clone()]),
        )
        .chain([review.name.clone(), review.version.clone()])
        .collect();
    assert!(all.iter().all(|t| !t.contains(rlo)), "{all:?}");
    assert_eq!(review.skills[0].description, "Safe\u{FFFD}gnp.exe");
    assert!(review.skills[0]
        .skill_md
        .text
        .contains("Body \u{FFFD} here."));
    assert_eq!(review.prompts[0].text.text, "Prompt \u{FFFD} text");
    // The skipped items: the manifest entries and the folder, cleaned and cut.
    assert!(review.skipped.len() >= 4, "{:?}", review.skipped);
    assert!(review.skipped.iter().any(
        |s| s.item == "nope\u{FFFD}" && s.reason == "pi.skills: nope\u{FFFD} matches no skill"
    ));
    assert!(review
        .skipped
        .iter()
        .any(|s| s.item == "skills/x\u{FFFD}y" && s.reason == "No description"));
    // A path rule inside a root: the reason names the file.
    assert!(
        review
            .skipped
            .iter()
            .any(|s| s.item == "skills/z" && s.reason.contains("bad\u{FFFD}.txt")),
        "{:?}",
        review.skipped
    );
    for s in &review.skipped {
        assert!(s.item.chars().count() <= 300, "{}", s.item.len());
        assert!(s.reason.chars().count() <= 300, "{}", s.reason.len());
    }
}

// ---------------------------------------------------------------- staging

#[test]
fn staged_reviews_capped_at_8() {
    let data = Data::new();
    let skills = data.skills();
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    w.start_file("one/SKILL.md", zip::write::SimpleFileOptions::default())
        .unwrap();
    w.write_all(md("one", "One.").as_bytes()).unwrap();
    let zip = w.finish().unwrap().into_inner();
    let ImportReview::Skill(single) = skills.import(&zip).unwrap() else {
        panic!("a skill")
    };
    let archive = pack(&[("skills/k/SKILL.md", s(&md("k", "K.")))]);
    let reviews: Vec<UiPackageReview> = (0..9).map(|_| package(&skills, &archive)).collect();
    let closed = "This review is no longer open; review again";
    // Nine packages after the single skill: the skill's and the first package's are gone.
    assert_eq!(
        skills.approve_review(&single.id).unwrap_err().to_string(),
        closed
    );
    assert_eq!(
        skills
            .approve_package(&reviews[0].id)
            .unwrap_err()
            .to_string(),
        closed
    );
    // A package's id is not a skill review's, and the refusal keeps it open.
    assert_eq!(
        skills
            .approve_review(&reviews[8].id)
            .unwrap_err()
            .to_string(),
        closed
    );
    let r = skills.approve_package(&reviews[8].id).unwrap();
    assert_eq!(results(&r), [ok("skill", "k")]);
}

async fn within<T>(what: &str, f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(60), f)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within 60 s"))
}

#[tokio::test]
async fn staged_file_cap_16_mib() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let staging = tmp.path().join("staging");
    std::fs::create_dir_all(&staging).unwrap();
    let mut cfg = AppConfig::new(
        test_config(&data, "http://127.0.0.1:9"),
        RecordingPlatform::new(),
    );
    cfg.attachments_staging = Some(staging.clone());
    let app = App::new(cfg);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);

    // 17 MiB: refused, and the staged file is removed.
    let staged = staging.join("att1.tmp");
    std::fs::write(&staged, noise(17 << 20)).unwrap();
    let err = app
        .import_skill(staged.to_str().unwrap())
        .await
        .unwrap_err();
    assert_eq!(err.user_message(), "The package is over 16 MiB compressed");
    assert!(!staged.exists());

    // A 9 MiB package (over 2d's 8 MiB, under 16 MiB) reads; its dist/ is never extracted.
    let archive = pack(&[
        ("skills/big-pack/SKILL.md", s(&md("big-pack", "Big pack."))),
        ("prompts/bp.md", s("bp")),
        ("dist/blob.bin", noise(9 << 20)),
    ]);
    assert!(archive.len() > 9 << 20, "{}", archive.len());
    let staged = staging.join("att2.tmp");
    std::fs::write(&staged, &archive).unwrap();
    let import = app.import_skill(staged.to_str().unwrap()).await.unwrap();
    assert!(import.skill.is_none());
    let review = import.package.unwrap();
    assert_eq!(review.skills.len(), 1);
    let r = app.approve_package(&review.id).await.unwrap();
    assert_eq!(results(&r), [ok("skill", "big-pack"), ok("prompt", "bp")]);
    let mut rx = app.watch_skills();
    tokio::time::timeout(
        Duration::from_secs(30),
        rx.wait_for(|l| {
            l.iter()
                .any(|s| s.key == "user/big-pack" && s.state == "on")
        }),
    )
    .await
    .expect("Settings shows the imported skill on")
    .unwrap();
    assert!(data.join("vfs/files/prompts/bp.md").is_file());
    within("shutdown", app.shutdown()).await.unwrap();
}

// ---------------------------------------------------------------- fix round 1

#[test]
fn users_hidden_template_never_touched() {
    let data = Data::new();
    let skills = data.skills();
    // `.pidroid-new-p.md` is a template name: the user's own, which an earlier temporary-file
    // name would have removed.
    std::fs::create_dir_all(data.files().join("prompts")).unwrap();
    std::fs::write(data.prompt(".pidroid-new-p"), "mine").unwrap();
    assert_eq!(user_template_count(&data.files()).unwrap(), 1);
    let review = package(&skills, &pack(&[("prompts/p.md", s("theirs"))]));
    let r = skills.approve_package(&review.id).unwrap();
    assert_eq!(results(&r), [ok("prompt", "p")]);
    assert_eq!(
        std::fs::read(data.prompt(".pidroid-new-p")).unwrap(),
        b"mine"
    );
    assert_eq!(std::fs::read(data.prompt("p")).unwrap(), b"theirs");
    assert_eq!(user_template_count(&data.files()).unwrap(), 2);
    let mut names: Vec<String> = std::fs::read_dir(data.files().join("prompts"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, [".pidroid-new-p.md", "p.md"]);
}

#[test]
fn prompts_not_a_folder_fails_prompts_only() {
    let data = Data::new();
    let skills = data.skills();
    // Before the review: a regular file where the folder goes.
    std::fs::write(data.files().join("prompts"), "a file").unwrap();
    assert_eq!(user_template_count(&data.files()).unwrap(), 0);
    let review = package(
        &skills,
        &pack(&[
            ("skills/k/SKILL.md", s(&md("k", "K."))),
            ("prompts/p.md", s("p")),
        ]),
    );
    assert_eq!((review.skills.len(), review.prompts.len()), (1, 1));
    let r = skills.approve_package(&review.id).unwrap();
    assert_eq!(results(&r)[0], ok("skill", "k"));
    assert!(r[1].error.is_some(), "{r:?}");
    assert_eq!(skills.state(&SkillKey::User("k".into())), SkillState::On);
    assert_eq!(
        std::fs::read(data.files().join("prompts")).unwrap(),
        b"a file"
    );
}

#[test]
fn symlinked_prompts_neither_counted_nor_written() {
    let tmp = tempfile::tempdir().unwrap();
    let elsewhere = tmp.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("t.md"), "t").unwrap();
    let files = tmp.path().join("files");
    std::fs::create_dir(&files).unwrap();
    std::os::unix::fs::symlink(&elsewhere, files.join("prompts")).unwrap();
    assert_eq!(user_template_count(&files).unwrap(), 0);
    assert!(write_new_template(&files, "n", "n").is_err());
    assert!(!elsewhere.join("n.md").exists());
}
