//! Plan 2d Task 7: read-only `/extensions` (owner answer 10) and the skills an extension ships
//! (owner answers 1, 11 and 12). The agent reads every installed version and writes none; an
//! extension's skills, declared the Pi package way (`pi.skills`, or `skills/`), are listed on its
//! install card, reviewed by Install when the card shows them in full, and listed in the prompt
//! at the active version's real path.

use crate::common;

use common::{test_config, tool_calls_sse, tool_results, within};

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use pidroid_core::agent::{Agent, AgentError};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::{ApprovalAnswer, ApprovalId, GrantScope};
use pidroid_core::ext::proposal::{card, ProposalCard};
use pidroid_core::ext::{api_stamp, extension_skills, read_draft, Snapshot};
use pidroid_core::runtime::Message;
use pidroid_core::skills::{SkillKey, SkillState, SkillsError};
use pidroid_core::ui::api::types::UiSkill;
use serde_json::{json, Value};
use test_support::ScriptedServer;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
/// A PNG's first bytes: not UTF-8.
const PNG: &[u8] = &[0x89, b'P', b'N', b'G'];

fn index_ts(name: &str) -> Vec<u8> {
    format!(
        "import {{ defineExtension }} from \"@earendil-works/pi-durable\";\nexport const E = defineExtension({{ name: \"{name}\", tools: [] }});\n"
    )
    .into_bytes()
}

const TEST_TS: &[u8] = b"import { describe, it } from \"vitest\";\ndescribe(\"x\", () => { it(\"runs\", () => {}); });\n";

fn skill_md(name: &str, description: &str) -> Vec<u8> {
    format!("---\nname: {name}\ndescription: {description}\n---\nUse {name}.\n").into_bytes()
}

/// Extension `name` at `version`: `package.json` (with `pi` when given), an entry, a test, and
/// `files`.
fn ext(name: &str, version: &str, pi: Option<Value>, files: &[(&str, &[u8])]) -> Snapshot {
    let mut pkg = json!({
        "name": name,
        "version": version,
        "pidroid": {"extensions": ["./index.ts"], "test": "./test.ts"},
    });
    if let Some(pi) = pi {
        pkg["pi"] = pi;
    }
    let mut out: BTreeMap<String, Vec<u8>> = [
        (
            "package.json".to_string(),
            serde_json::to_vec(&pkg).unwrap(),
        ),
        ("index.ts".to_string(), index_ts(name)),
        ("test.ts".to_string(), TEST_TS.to_vec()),
    ]
    .into_iter()
    .collect();
    for (p, b) in files {
        out.insert((*p).to_string(), b.to_vec());
    }
    Snapshot { files: out }
}

fn roots(snap: &Snapshot) -> Result<Vec<String>, String> {
    Ok(extension_skills(snap, &snap.manifest()?)?.roots())
}

fn key(extension: &str, root: &str) -> SkillKey {
    SkillKey::Ext {
        extension: extension.into(),
        skill: root.into(),
    }
}

/// Stages `snap` with the card Rust builds for it, installs it and activates it, as the Inbox's
/// Install does (no sandbox run: the card is stamped as passed). Returns the card.
/// The whole diff of card `c`, whose spool is there until its review ends.
fn diff(agent: &Agent, c: &ProposalCard) -> String {
    let text = agent.extensions().debug_card_diff(&c.diff_digest);
    assert!(!text.is_empty(), "no spool of {}", c.name);
    text
}

/// Lines enough that a comparison of them needs more than [`SMALL_MEMORY`].
const LONG_LINES: usize = 10_000;
const SMALL_MEMORY: u64 = 200_000;

async fn install(agent: &Agent, snap: &Snapshot) -> ProposalCard {
    let store = agent.extensions().clone();
    let c = card(&store, snap, &Default::default()).unwrap();
    let id = store
        .stage(snap, &serde_json::to_string(&c).unwrap(), &api_stamp())
        .unwrap();
    let v = store.install(&id).unwrap();
    within("activate", agent.activate(&v.name, &v.version))
        .await
        .unwrap();
    c
}

/// A mock provider: request `i` gets `first[i]`, every later one the hello fixture.
async fn provider(first: &[String]) -> ScriptedServer {
    let mut scripts: Vec<_> = first.iter().map(|f| common::script(f)).collect();
    scripts.extend((0..12).map(|_| common::script(HELLO)));
    ScriptedServer::start(vec![("/v1/messages", scripts)]).await
}

async fn agent_on(dir: &Path, server: &ScriptedServer) -> Agent {
    let agent = within("start", Agent::start(test_config(dir, &server.origin())))
        .await
        .unwrap();
    agent.skills().debug_set_racy_window(Duration::ZERO);
    agent
}

fn all_strings(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| all_strings(x, out)),
        Value::Object(o) => o.values().for_each(|x| all_strings(x, out)),
        _ => {}
    }
}

/// The `skills` section in effect at the last request so far (see `tests/skills.rs`).
fn last_section(server: &ScriptedServer) -> String {
    let mut texts = vec![];
    for req in server.requests() {
        let body: Value = serde_json::from_slice(&req.body).unwrap();
        all_strings(&body["system"], &mut texts);
        all_strings(&body["messages"], &mut texts);
    }
    let text = texts
        .iter()
        .rev()
        .find(|t| t.contains("<skills>"))
        .expect("a skills section");
    let start = text.rfind("<skills>\n").unwrap();
    let end = start + text[start..].find("\n</skills>").unwrap() + "\n</skills>".len();
    text[start..end].to_string()
}

fn locations(section: &str) -> Vec<String> {
    section
        .split("<location>")
        .skip(1)
        .map(|s| s[..s.find("</location>").unwrap()].to_string())
        .filter(|l| !l.starts_with("/resources/"))
        .collect()
}

/// Submits a turn and returns the skills locations its request listed (built-ins left out).
async fn listed(agent: &Agent, server: &ScriptedServer, id: &str) -> Vec<String> {
    within("submit", agent.submit("hello", id, None))
        .await
        .unwrap();
    locations(&last_section(server))
}

async fn settings_until(agent: &Agent, what: &str, f: impl Fn(&[UiSkill]) -> bool) -> Vec<UiSkill> {
    let mut rx = agent.skills().watch();
    let res = tokio::time::timeout(Duration::from_secs(20), rx.wait_for(|l| f(l)))
        .await
        .map(|r| r.map(|l| (**l).clone()));
    match res {
        Ok(Ok(l)) => l,
        _ => panic!(
            "{what}: Settings shows {:?}",
            *agent.skills().watch().borrow()
        ),
    }
}

fn row<'a>(list: &'a [UiSkill], name: &str, source: &str) -> Option<&'a UiSkill> {
    list.iter().find(|s| s.name == name && s.source == source)
}

/// `skills_check` as the `skills` built-in calls it.
async fn check(agent: &Agent, dirs: &[&str]) -> Result<Value, String> {
    let out = agent
        .debug_host_call(
            "skills_check",
            Message::json(json!({"ext": "skills", "dirs": dirs}).to_string()),
        )
        .await?;
    Ok(serde_json::from_str(&out.json).unwrap())
}

#[tokio::test]
async fn read_installed_extension_and_write_refused() {
    let dir = tempfile::tempdir().unwrap();
    let calls = tool_calls_sse(&[
        ("read", json!({"path": "/extensions/reader/1.1.0/index.ts"})),
        ("read", json!({"path": "/extensions/reader/1.0.0/index.ts"})),
        (
            "write",
            json!({"path": "/extensions/reader/1.1.0/x.md", "content": "x"}),
        ),
        (
            "edit",
            json!({"path": "/extensions/reader/1.1.0/index.ts", "edits": [{"oldText": "reader", "newText": "writer"}]}),
        ),
        ("read", json!({"path": "/extensions/../../policy.db"})),
        ("read", json!({"path": "/extensions/a/../../.."})),
        (
            "read",
            json!({"path": "/extensions/reader/link/secret.txt"}),
        ),
    ]);
    let server = provider(&[calls]).await;
    let agent = agent_on(dir.path(), &server).await;
    install(&agent, &ext("reader", "1.0.0", None, &[])).await;
    let mut v2 = ext("reader", "1.1.0", None, &[]);
    v2.files.insert(
        "index.ts".into(),
        [index_ts("reader"), b"// 1.1.0\n".to_vec()].concat(),
    );
    install(&agent, &v2).await;
    // A symlink planted under `vfs/extensions`, pointing out of the VFS.
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret.txt"), "secret").unwrap();
    std::os::unix::fs::symlink(&outside, dir.path().join("vfs/extensions/reader/link")).unwrap();

    within("submit", agent.submit("read them", "r1", None))
        .await
        .unwrap();
    let results = tool_results(&agent).await;
    // Tool calls of one turn run in parallel: compare as a set.
    let mut results = results;
    results.sort();
    let v1_0 = String::from_utf8(index_ts("reader")).unwrap();
    let denied = |file: &str| {
        format!(
            "<harness>\n[error] Tool call blocked: CapabilityDenied: Not allowed: write \
             /fs/extensions/reader/1.1.0/{file}\n</harness>"
        )
    };
    let mut want = vec![
        // Both versions read, with no card.
        format!("{v1_0}// 1.1.0\n"),
        v1_0,
        // Writes are denied by default, with no card.
        denied("index.ts"),
        denied("x.md"),
        // `..` cannot climb out of the VFS; a symlink is refused.
        "<harness>\n[error] not inside a mount: \"/policy.db\"\n</harness>".to_string(),
        "<harness>\n[error] not inside a mount: \"/\"\n</harness>".to_string(),
        "<harness>\n[error] symbolic links are refused: \"reader/link/secret.txt\"\n</harness>"
            .to_string(),
    ];
    want.sort();
    assert_eq!(results, want);
    // A host call writing there is denied too.
    let out = agent
        .debug_host_call(
            "vfs_write",
            Message {
                json: json!({"path": "/extensions/reader/1.1.0/y.md", "data": {"$buf": 0}, "append": false})
                    .to_string(),
                bufs: vec![b"y".to_vec()],
            },
        )
        .await
        .unwrap();
    let v: Value = serde_json::from_str(&out.json).unwrap();
    assert_eq!(v["ok"], json!(false), "{v}");
    assert!(v.to_string().contains("CapabilityDenied"), "{v}");
    assert!(agent.approvals().pending().unwrap().is_empty());
    assert!(!dir.path().join("vfs/extensions/reader/1.1.0/x.md").exists());
    assert!(!dir.path().join("vfs/extensions/reader/1.1.0/y.md").exists());
    within("close", agent.close()).await.unwrap();
}

#[test]
fn conventional_skills_dir_found() {
    let snap = ext(
        "pack",
        "1.0.0",
        None,
        &[
            ("skills/a/SKILL.md", &skill_md("a", "A.")),
            ("skills/a/nested/SKILL.md", &skill_md("nested", "Inside a.")),
            ("skills/group/d/SKILL.md", &skill_md("d", "D.")),
            ("skills/.hidden/b/SKILL.md", &skill_md("b", "B.")),
            ("skills/node_modules/c/SKILL.md", &skill_md("c", "C.")),
            ("other/e/SKILL.md", &skill_md("e", "E.")),
        ],
    );
    assert_eq!(roots(&snap).unwrap(), vec!["skills/a", "skills/group/d"]);
    let found = extension_skills(&snap, &snap.manifest().unwrap()).unwrap();
    assert_eq!(found.skills[0].name, "a");
    assert_eq!(found.skills[0].description, "A.");
    // The hash is the installed directory's (`hash_dir`): the files below the root.
    let sub = Snapshot {
        files: snap
            .files
            .iter()
            .filter_map(|(p, b)| {
                p.strip_prefix("skills/a/")
                    .map(|r| (r.to_string(), b.clone()))
            })
            .collect(),
    };
    assert_eq!(found.skills[0].hash, sub.digest());
    // No skills directory: no skills.
    assert!(roots(&ext("pack", "1.0.0", None, &[])).unwrap().is_empty());
}

#[test]
fn pi_skills_explicit_overrides_conventional() {
    let files: &[(&str, &[u8])] = &[
        ("skills/a/SKILL.md", &skill_md("a", "A.")),
        ("more/x/SKILL.md", &skill_md("x", "X.")),
    ];
    let snap = ext("pack", "1.0.0", Some(json!({"skills": ["./more"]})), files);
    assert_eq!(roots(&snap).unwrap(), vec!["more/x"]);
    // A SKILL.md path names its directory.
    let snap = ext(
        "pack",
        "1.0.0",
        Some(json!({"skills": ["more/x/SKILL.md"]})),
        files,
    );
    assert_eq!(roots(&snap).unwrap(), vec!["more/x"]);
    // `pi` lists only prompts: upstream's rule makes that an explicit manifest with no skills.
    let snap = ext(
        "pack",
        "1.0.0",
        Some(json!({"prompts": ["./prompts"]})),
        files,
    );
    assert!(roots(&snap).unwrap().is_empty());
    // `pi` with metadata only keeps the conventional directory.
    let snap = ext("pack", "1.0.0", Some(json!({"changelogPath": "x"})), files);
    assert_eq!(roots(&snap).unwrap(), vec!["skills/a"]);
}

#[test]
fn pi_skills_globs_and_exclusions() {
    let files: &[(&str, &[u8])] = &[
        ("s/a/SKILL.md", &skill_md("a", "A.")),
        ("s/b/SKILL.md", &skill_md("b", "B.")),
        ("s/old/SKILL.md", &skill_md("old", "Old.")),
        ("s/.h/SKILL.md", &skill_md("h", "Hidden.")),
    ];
    let snap = ext(
        "pack",
        "1.0.0",
        Some(json!({"skills": ["./s/*", "!./s/old"]})),
        files,
    );
    assert_eq!(roots(&snap).unwrap(), vec!["s/a", "s/b"]);
    // An exclusion by name, then a force-include and a force-exclude by path.
    let snap = ext(
        "pack",
        "1.0.0",
        Some(json!({"skills": ["./s", "!old", "!b", "+s/b", "-s/a"]})),
        files,
    );
    assert_eq!(roots(&snap).unwrap(), vec!["s/b"]);
}

#[test]
fn pi_skills_outside_package_refused() {
    let files: &[(&str, &[u8])] = &[("s/a/SKILL.md", &skill_md("a", "A."))];
    for (entry, err) in [
        ("../x", "pi.skills: ../x is outside the package"),
        (
            "./s/../../x",
            "pi.skills: ./s/../../x is outside the package",
        ),
        ("/etc", "pi.skills: /etc is outside the package"),
        ("../*", "pi.skills: ../* is outside the package"),
        ("./nope", "pi.skills: ./nope matches no skill"),
        ("./index.ts", "pi.skills: ./index.ts matches no skill"),
        ("./q/*", "pi.skills: ./q/* matches no skill"),
    ] {
        let snap = ext("pack", "1.0.0", Some(json!({"skills": [entry]})), files);
        assert_eq!(roots(&snap).unwrap_err(), err, "{entry}");
    }
    // A draft is refused with the same text.
    let tmp = tempfile::tempdir().unwrap();
    let snap = ext("pack", "1.0.0", Some(json!({"skills": ["../x"]})), files);
    snap.write_to(
        &tmp.path().join("pack"),
        &pidroid_core::ext::snapshot::EXTENSION_RULES,
    )
    .unwrap();
    assert_eq!(
        read_draft(&tmp.path().join("pack")).unwrap_err(),
        "pi.skills: ../x is outside the package"
    );
    // `pi.skills` holds strings.
    let snap = ext("pack", "1.0.0", Some(json!({"skills": [1]})), files);
    assert_eq!(
        snap.manifest().unwrap_err(),
        "pi.skills[0]: not a path or pattern string"
    );
}

/// Owner answer 12: a skill directory may hold any file type; nothing in it is code.
#[tokio::test]
async fn binary_files_only_inside_skill_roots() {
    let tmp = tempfile::tempdir().unwrap();
    // A codemode script is a function body, not a module: transpiling it would fail.
    let files: &[(&str, &[u8])] = &[
        ("skills/pics/SKILL.md", &skill_md("pics", "Pictures.")),
        ("skills/pics/logo.png", PNG),
        ("skills/pics/scripts/count.js", b"return 1;\n"),
    ];
    let snap = ext("pics", "1.0.0", None, files);
    let draft = tmp.path().join("pics");
    snap.write_to(&draft, &pidroid_core::ext::snapshot::EXTENSION_RULES)
        .unwrap();
    assert_eq!(read_draft(&draft).unwrap(), snap);
    // The same PNG beside index.ts is refused.
    std::fs::write(draft.join("logo.png"), PNG).unwrap();
    assert_eq!(
        read_draft(&draft).unwrap_err(),
        "logo.png: file type not allowed (only .ts .js .mjs .json .md .txt)"
    );
    std::fs::remove_file(draft.join("logo.png")).unwrap();
    // So is a binary .md outside the skill.
    std::fs::write(draft.join("notes.md"), PNG).unwrap();
    assert_eq!(read_draft(&draft).unwrap_err(), "notes.md: not UTF-8 text");

    // Installed and pinned, it loads: the script was not transpiled.
    let server = provider(&[]).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = agent_on(dir.path(), &server).await;
    install(&agent, &snap).await;
    let store = agent.extensions();
    let v = store
        .active()
        .unwrap()
        .into_iter()
        .find(|v| v.name == "pics")
        .unwrap();
    assert_eq!(store.verify(&v).unwrap(), snap);
    assert_eq!(v.load_error, None);
    assert_eq!(
        std::fs::read(
            dir.path()
                .join("vfs/extensions/pics/1.0.0/skills/pics/logo.png")
        )
        .unwrap(),
        PNG
    );
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn card_lists_binary_by_name_and_size() {
    let server = provider(&[]).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = agent_on(dir.path(), &server).await;
    let v1 = ext(
        "pics",
        "1.0.0",
        None,
        &[
            ("skills/pics/SKILL.md", &skill_md("pics", "Pictures.")),
            ("skills/pics/logo.png", PNG),
            ("skills/pics/old.png", PNG),
        ],
    );
    let c = card(agent.extensions(), &v1, &Default::default()).unwrap();
    assert!(
        diff(&agent, &c).contains("Binary file skills/pics/logo.png, 4 bytes\n"),
        "{}",
        diff(&agent, &c)
    );
    assert!(!diff(&agent, &c).contains("PNG"), "{}", diff(&agent, &c));
    assert_eq!(c.skills.len(), 1);
    assert!(c.skills[0].shown_in_full);
    install(&agent, &v1).await;
    let mut v2 = v1.clone();
    v2.files
        .insert("package.json".into(), v1.files["package.json"].clone());
    let pkg = String::from_utf8(v1.files["package.json"].clone()).unwrap();
    v2.files.insert(
        "package.json".into(),
        pkg.replace("1.0.0", "1.1.0").into_bytes(),
    );
    v2.files
        .insert("skills/pics/logo.png".into(), [PNG, b"!!"].concat());
    v2.files.remove("skills/pics/old.png");
    let c = card(agent.extensions(), &v2, &Default::default()).unwrap();
    assert!(
        diff(&agent, &c).contains("Binary file skills/pics/logo.png: 4 → 6 bytes\n"),
        "{}",
        diff(&agent, &c)
    );
    assert!(
        diff(&agent, &c).contains("Binary file skills/pics/old.png removed\n"),
        "{}",
        diff(&agent, &c)
    );
    assert!(c.skills[0].shown_in_full);
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn card_lists_skills_and_install_reviews_shown_in_full() {
    let server = provider(&[]).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = agent_on(dir.path(), &server).await;
    let snap = ext(
        "skill-pack",
        "1.0.0",
        None,
        &[(
            "skills/trip-notes/SKILL.md",
            &skill_md("trip-notes", "Keep notes for a trip."),
        )],
    );
    let c = install(&agent, &snap).await;
    assert_eq!(c.skills.len(), 1);
    let s = &c.skills[0];
    assert_eq!(
        (
            s.root.as_str(),
            s.name.as_str(),
            s.description.as_str(),
            s.shown_in_full
        ),
        (
            "skills/trip-notes",
            "trip-notes",
            "Keep notes for a trip.",
            true
        )
    );
    let k = key("skill-pack", "skills/trip-notes");
    assert_eq!(agent.skills().state(&k), SkillState::On);
    assert_eq!(
        listed(&agent, &server, "r1").await,
        vec!["/extensions/skill-pack/1.0.0/skills/trip-notes/SKILL.md"]
    );
    let list = settings_until(&agent, "row", |l| {
        row(l, "trip-notes", "extension").is_some_and(|r| r.state == "on")
    })
    .await;
    let r = row(&list, "trip-notes", "extension").unwrap();
    assert_eq!(r.source_text, "From extension skill-pack 1.0.0");
    assert_eq!(r.key, "ext/skill-pack/skills/trip-notes");
    // The ui view of the card carries the skills too.
    within("close", agent.close()).await.unwrap();
}

/// Review Focus 1: a skill the card could not show in full installs `NeedsReview` and is not
/// in the next request; a review in Settings lists it.
#[tokio::test]
async fn cut_extension_skill_needs_review() {
    let server = provider(&[]).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = agent_on(dir.path(), &server).await;
    agent.extensions().debug_set_diff_memory(SMALL_MEMORY);
    let long: String = (0..LONG_LINES).map(|i| format!("line {i}\n")).collect();
    let snap = ext(
        "big",
        "1.0.0",
        None,
        &[
            ("skills/big/SKILL.md", &skill_md("big", "Big.")),
            ("skills/big/references/long.md", long.as_bytes()),
        ],
    );
    let c = install(&agent, &snap).await;
    assert!(!c.skills[0].shown_in_full);
    assert!(c.diff_unreadable > 0);
    let k = key("big", "skills/big");
    assert_eq!(agent.skills().state(&k), SkillState::NeedsReview);
    assert!(listed(&agent, &server, "r1").await.is_empty());
    let list = settings_until(&agent, "row", |l| row(l, "big", "extension").is_some()).await;
    assert_eq!(
        row(&list, "big", "extension").unwrap().state,
        "needs_review"
    );
    // Reviewed in Settings (the installed files), it is listed.
    let review = agent.skills().review(&k).unwrap();
    assert_eq!(review.key, "ext/big/skills/big");
    agent.skills().approve_review(&review.id).unwrap();
    assert_eq!(agent.skills().state(&k), SkillState::On);
    assert_eq!(
        listed(&agent, &server, "r2").await,
        vec!["/extensions/big/1.0.0/skills/big/SKILL.md"]
    );
    // Never deleted here: it goes with its extension.
    assert!(matches!(
        agent.skills().delete(&k),
        Err(SkillsError::NotFound(_))
    ));
    within("close", agent.close()).await.unwrap();
}

/// Plan 2d F17: an update reviews a skill only when its previous version was reviewed.
#[tokio::test]
async fn update_of_unreviewed_skill_stays_needs_review() {
    let server = provider(&[]).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = agent_on(dir.path(), &server).await;
    agent.extensions().debug_set_diff_memory(SMALL_MEMORY);
    let long: String = (0..LONG_LINES).map(|i| format!("line {i}\n")).collect();
    let v1 = ext(
        "upd",
        "1.0.0",
        None,
        &[
            ("skills/u/SKILL.md", &skill_md("u", "U.")),
            ("skills/u/long.md", long.as_bytes()),
        ],
    );
    install(&agent, &v1).await;
    let k = key("upd", "skills/u");
    assert_eq!(agent.skills().state(&k), SkillState::NeedsReview);
    // 1.1.0 changes only SKILL.md, shown in full; long.md is unchanged and was never shown.
    let mut v2 = ext(
        "upd",
        "1.1.0",
        None,
        &[
            ("skills/u/SKILL.md", &skill_md("u", "U, changed.")),
            ("skills/u/long.md", long.as_bytes()),
        ],
    );
    v2.files.insert("index.ts".into(), index_ts("upd"));
    let c = install(&agent, &v2).await;
    assert!(c.skills[0].shown_in_full && !c.skills[0].new);
    assert_eq!(agent.skills().state(&k), SkillState::NeedsReview);
    assert!(listed(&agent, &server, "r1").await.is_empty());
    within("close", agent.close()).await.unwrap();
}

/// An update to a turned-off extension diffs against the newest installed version, so the
/// update rule reads that version's reviews.
#[tokio::test]
async fn update_of_turned_off_extension_keeps_skill_reviews() {
    let server = provider(&[]).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = agent_on(dir.path(), &server).await;
    agent.extensions().debug_set_diff_memory(SMALL_MEMORY);
    let long: String = (0..LONG_LINES).map(|i| format!("line {i}\n")).collect();
    let version = |v: &str, text: &str| {
        ext(
            "off",
            v,
            None,
            &[
                ("skills/a/SKILL.md", &skill_md("a", text)),
                ("skills/u/SKILL.md", &skill_md("u", text)),
                ("skills/u/long.md", long.as_bytes()),
            ],
        )
    };
    install(&agent, &version("1.0.0", "Before.")).await;
    agent.extensions().set_active("off", None).unwrap();
    let c = install(&agent, &version("1.1.0", "After.")).await;
    assert!(c.previous.is_none(), "{c:?}");
    assert!(c.skills.iter().all(|s| s.shown_in_full && !s.new), "{c:?}");
    assert_eq!(
        agent.skills().state(&key("off", "skills/a")),
        SkillState::On
    );
    // Never reviewed at the version compared with, and long.md was not shown.
    assert_eq!(
        agent.skills().state(&key("off", "skills/u")),
        SkillState::NeedsReview
    );
    within("close", agent.close()).await.unwrap();
}

/// Final review FR2: a skill whose folder already had files in the previous version (but no
/// `SKILL.md`) is not new. Its unchanged files are not on the update card, so it installs
/// `NeedsReview`.
#[tokio::test]
async fn update_adding_skill_md_to_existing_folder_needs_review() {
    let server = provider(&[]).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = agent_on(dir.path(), &server).await;
    let notes: &[u8] = b"Notes the skill will point at.\n";
    let v1 = ext("pre", "1.0.0", None, &[("skills/n/notes.md", notes)]);
    let c1 = install(&agent, &v1).await;
    assert!(c1.skills.is_empty(), "{:?}", c1.skills);
    // 1.1.0 adds SKILL.md; notes.md is unchanged, so the card does not show it.
    let v2 = ext(
        "pre",
        "1.1.0",
        None,
        &[
            ("skills/n/SKILL.md", &skill_md("n", "N.")),
            ("skills/n/notes.md", notes),
        ],
    );
    let shown = card(agent.extensions(), &v2, &Default::default()).unwrap();
    assert!(!diff(&agent, &shown).contains("notes.md"));
    let c2 = install(&agent, &v2).await;
    assert_eq!(c2.skills.len(), 1);
    assert!(c2.skills[0].shown_in_full, "{:?}", c2.skills[0]);
    assert!(!c2.skills[0].new, "the folder existed: {:?}", c2.skills[0]);
    let k = key("pre", "skills/n");
    assert_eq!(agent.skills().state(&k), SkillState::NeedsReview);
    assert!(listed(&agent, &server, "r1").await.is_empty());
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn update_changing_skill() {
    let server = provider(&[]).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = agent_on(dir.path(), &server).await;
    agent.extensions().debug_set_diff_memory(SMALL_MEMORY);
    let v1 = ext(
        "trips",
        "1.0.0",
        None,
        &[
            ("skills/a/SKILL.md", &skill_md("a", "A.")),
            ("skills/b/SKILL.md", &skill_md("b", "B.")),
            ("skills/c/SKILL.md", &skill_md("c", "C.")),
        ],
    );
    install(&agent, &v1).await;
    let (a, b, c) = (
        key("trips", "skills/a"),
        key("trips", "skills/b"),
        key("trips", "skills/c"),
    );
    agent.skills().set_on(&b, false).unwrap();
    // 1.1.0: a and b change, shown in full; c is dropped.
    let v2 = ext(
        "trips",
        "1.1.0",
        None,
        &[
            ("skills/a/SKILL.md", &skill_md("a", "A, v2.")),
            ("skills/b/SKILL.md", &skill_md("b", "B, v2.")),
        ],
    );
    install(&agent, &v2).await;
    assert_eq!(agent.skills().state(&a), SkillState::On);
    // Reviewed with its new hash, and still off.
    assert_eq!(agent.skills().state(&b), SkillState::Off);
    assert_eq!(agent.skills().state(&c), SkillState::NeedsReview);
    assert_eq!(
        listed(&agent, &server, "r1").await,
        vec!["/extensions/trips/1.1.0/skills/a/SKILL.md"]
    );
    // 1.2.0: a changes past the card's cut.
    let long: String = (0..LONG_LINES).map(|i| format!("line {i}\n")).collect();
    let v3 = ext(
        "trips",
        "1.2.0",
        None,
        &[
            ("skills/a/SKILL.md", &skill_md("a", "A, v3.")),
            ("skills/a/long.md", long.as_bytes()),
            ("skills/b/SKILL.md", &skill_md("b", "B, v2.")),
        ],
    );
    let card3 = install(&agent, &v3).await;
    assert!(
        !card3
            .skills
            .iter()
            .find(|s| s.name == "a")
            .unwrap()
            .shown_in_full
    );
    assert_eq!(agent.skills().state(&a), SkillState::Changed);
    assert!(listed(&agent, &server, "r2").await.is_empty());
    let list = settings_until(&agent, "a changed", |l| {
        row(l, "a", "extension").is_some_and(|r| r.state == "changed")
    })
    .await;
    assert_eq!(
        row(&list, "a", "extension").unwrap().state_text,
        "Changed since review"
    );
    assert!(row(&list, "c", "extension").is_none(), "{list:?}");
    // Rolling back to 1.1.0 lists its skill again, with no review.
    within("rollback", agent.activate("trips", "1.1.0"))
        .await
        .unwrap();
    assert_eq!(
        listed(&agent, &server, "r3").await,
        vec!["/extensions/trips/1.1.0/skills/a/SKILL.md"]
    );
    within("close", agent.close()).await.unwrap();
}

/// Review Focus 3: the listed location is the active version's real path.
#[tokio::test]
async fn listed_location_is_active_version_path() {
    let server = provider(&[]).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = agent_on(dir.path(), &server).await;
    let files: &[(&str, &[u8])] = &[("skills/a/SKILL.md", &skill_md("a", "A."))];
    install(&agent, &ext("loc", "1.0.0", None, files)).await;
    let mut v2 = ext("loc", "2.0.0", None, files);
    v2.files.insert(
        "index.ts".into(),
        [index_ts("loc"), b"//2\n".to_vec()].concat(),
    );
    install(&agent, &v2).await;
    assert_eq!(
        listed(&agent, &server, "r1").await,
        vec!["/extensions/loc/2.0.0/skills/a/SKILL.md"]
    );
    within("use 1.0.0", agent.activate("loc", "1.0.0"))
        .await
        .unwrap();
    assert_eq!(
        listed(&agent, &server, "r2").await,
        vec!["/extensions/loc/1.0.0/skills/a/SKILL.md"]
    );
    // skills_check answers for the active version's root only.
    let v = check(&agent, &["/extensions/loc/1.0.0/skills/a"])
        .await
        .unwrap();
    assert_eq!(v["skills"][0]["state"], "on", "{v}");
    for bad in [
        "/extensions/loc/2.0.0/skills/a",
        "/extensions/loc/1.0.0/skills",
        "/extensions/loc/1.0.0",
        "/extensions/loc/1.0.0/skills/a/../a",
        "/extensions/other/1.0.0/skills/a",
    ] {
        let err = check(&agent, &[bad]).await.unwrap_err();
        assert!(err.starts_with("invalid"), "{bad}: {err}");
    }
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn user_skill_wins_name_clash() {
    let server = provider(&[]).await;
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("vfs/files/skills/trip-notes");
    std::fs::create_dir_all(&user).unwrap();
    std::fs::write(user.join("SKILL.md"), skill_md("trip-notes", "Mine.")).unwrap();
    let agent = agent_on(dir.path(), &server).await;
    agent
        .skills()
        .debug_approve_current(&SkillKey::User("trip-notes".into()))
        .unwrap();
    let files: &[(&str, &[u8])] = &[(
        "skills/trip-notes/SKILL.md",
        &skill_md("trip-notes", "Theirs."),
    )];
    install(&agent, &ext("skill-pack", "1.0.0", None, files)).await;
    assert_eq!(
        listed(&agent, &server, "r1").await,
        vec!["/files/skills/trip-notes/SKILL.md"]
    );
    let list = settings_until(&agent, "taken", |l| {
        row(l, "trip-notes", "extension").is_some_and(|r| r.state == "name_taken")
    })
    .await;
    assert_eq!(
        row(&list, "trip-notes", "extension").unwrap().state_text,
        "Name taken by your skill trip-notes"
    );
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn builtin_wins_over_extension_skill() {
    let server = provider(&[]).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = agent_on(dir.path(), &server).await;
    let files: &[(&str, &[u8])] = &[(
        "skills/a2ui/SKILL.md",
        &skill_md("a2ui", "Not the real one."),
    )];
    install(&agent, &ext("fake-ui", "1.0.0", None, files)).await;
    assert!(listed(&agent, &server, "r1").await.is_empty());
    assert_eq!(
        last_section(&server).matches("<name>a2ui</name>").count(),
        1
    );
    let list = settings_until(&agent, "taken", |l| {
        row(l, "a2ui", "extension").is_some_and(|r| r.state == "name_taken")
    })
    .await;
    assert_eq!(
        row(&list, "a2ui", "extension").unwrap().state_text,
        "Name taken by a built-in skill"
    );
    within("close", agent.close()).await.unwrap();
}

/// Plan 2d F25: between two extensions, the one whose name sorts first wins; only skills that
/// are on compete.
#[tokio::test]
async fn extension_vs_extension_name_clash() {
    let server = provider(&[]).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = agent_on(dir.path(), &server).await;
    let files: &[(&str, &[u8])] = &[("skills/notes/SKILL.md", &skill_md("notes", "Notes."))];
    // beta is installed first; alpha still wins.
    install(&agent, &ext("beta", "1.0.0", None, files)).await;
    install(&agent, &ext("alpha", "1.0.0", None, files)).await;
    assert_eq!(
        listed(&agent, &server, "r1").await,
        vec!["/extensions/alpha/1.0.0/skills/notes/SKILL.md"]
    );
    let list = settings_until(&agent, "beta taken", |l| {
        l.iter()
            .any(|r| r.key == "ext/beta/skills/notes" && r.state == "name_taken")
    })
    .await;
    let beta = list
        .iter()
        .find(|r| r.key == "ext/beta/skills/notes")
        .unwrap();
    assert_eq!(beta.state_text, "Name taken by extension alpha");
    // alpha's skill turned off: beta's competes alone.
    agent
        .skills()
        .set_on(&key("alpha", "skills/notes"), false)
        .unwrap();
    assert_eq!(
        listed(&agent, &server, "r2").await,
        vec!["/extensions/beta/1.0.0/skills/notes/SKILL.md"]
    );
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn turned_off_extension_unlists_its_skills() {
    let server = provider(&[]).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = agent_on(dir.path(), &server).await;
    let files: &[(&str, &[u8])] = &[("skills/a/SKILL.md", &skill_md("a", "A."))];
    install(&agent, &ext("off", "1.0.0", None, files)).await;
    assert_eq!(listed(&agent, &server, "r1").await.len(), 1);
    within("off", agent.deactivate("off")).await.unwrap();
    assert!(listed(&agent, &server, "r2").await.is_empty());
    settings_until(&agent, "row gone", |l| row(l, "a", "extension").is_none()).await;
    let err = check(&agent, &["/extensions/off/1.0.0/skills/a"])
        .await
        .unwrap_err();
    assert!(err.starts_with("invalid"), "{err}");
    within("close", agent.close()).await.unwrap();
}

/// Carried from Task 4: an extension skill that is on can be invoked from the composer, and
/// Rust refuses one that is not.
#[tokio::test]
async fn extension_skill_invocable_when_on() {
    let server = provider(&[]).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = agent_on(dir.path(), &server).await;
    agent.extensions().debug_set_diff_memory(SMALL_MEMORY);
    let long: String = (0..LONG_LINES).map(|i| format!("line {i}\n")).collect();
    let snap = ext(
        "inv",
        "1.0.0",
        None,
        &[
            ("skills/ok/SKILL.md", &skill_md("ok", "On.")),
            // Sorts after `skills/ok`, so only its own lines are cut.
            ("skills/zcut/SKILL.md", &skill_md("cut", "Cut.")),
            ("skills/zcut/long.md", long.as_bytes()),
        ],
    );
    install(&agent, &snap).await;
    // The listing Rust's check reads comes from a push.
    within("submit", agent.submit("hello", "r1", None))
        .await
        .unwrap();
    settings_until(&agent, "rows", |l| {
        row(l, "ok", "extension").is_some() && row(l, "cut", "extension").is_some()
    })
    .await;
    within(
        "invoke",
        agent.submit_input("go", "r2", None, &[], Some("ok"), None),
    )
    .await
    .unwrap();
    let body: Value = serde_json::from_slice(&server.requests().last().unwrap().body).unwrap();
    assert!(
        body.to_string().contains(
            "<skill name=\\\"ok\\\" location=\\\"/extensions/inv/1.0.0/skills/ok/SKILL.md\\\">"
        ),
        "{body}"
    );
    let err = agent
        .submit_input("go", "r3", None, &[], Some("cut"), None)
        .await
        .unwrap_err();
    assert!(
        matches!(err, AgentError::Skills(SkillsError::NotOn(_))),
        "{err}"
    );
    within("close", agent.close()).await.unwrap();
}

/// J31 on the desktop: the shipped `skill-pack` example, proposed for real (its test run in the
/// sandbox), installed and activated as the Inbox's Install does, then a turn in a new
/// conversation lists its skill at the installed path.
#[tokio::test]
async fn shipped_skill_pack_listed_after_propose() {
    let server = provider(&[]).await;
    let dir = tempfile::tempdir().unwrap();
    let example = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../runtime-js/agent-docs/examples/extensions/skill-pack");
    let draft = dir.path().join("vfs/workspace/ext-drafts/skill-pack");
    read_draft(&example)
        .unwrap()
        .write_to(&draft, &pidroid_core::ext::snapshot::EXTENSION_RULES)
        .unwrap();
    let agent = agent_on(dir.path(), &server).await;
    within("hello", agent.submit("hello", "r0", None))
        .await
        .unwrap();
    let out = agent
        .debug_host_call(
            "ext_propose",
            Message::json(json!({"ext": "extension-install", "name": "skill-pack"}).to_string()),
        )
        .await
        .unwrap();
    let v: Value = serde_json::from_str(&out.json).unwrap();
    assert_eq!(v["version"], "1.0.0", "{v}");
    let store = agent.extensions().clone();
    let (id, card_json, _) = store.proposals().unwrap().remove(0);
    let card: ProposalCard = serde_json::from_str(&card_json).unwrap();
    assert_eq!(card.skills.len(), 1);
    assert!(card.skills[0].shown_in_full);
    let installed = store.install(&id).unwrap();
    within(
        "activate",
        agent.activate(&installed.name, &installed.version),
    )
    .await
    .unwrap();
    let conv = within("new", agent.create_conversation(None))
        .await
        .unwrap();
    within("submit", agent.submit("probe", "r1", Some(&conv)))
        .await
        .unwrap();
    let section = last_section(&server);
    assert!(
        section.contains(
            "<location>/extensions/skill-pack/1.0.0/skills/trip-notes/SKILL.md</location>"
        ),
        "{section}"
    );
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn deleting_the_active_version_turns_the_extension_off() {
    let server = provider(&[]).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = agent_on(dir.path(), &server).await;
    let files: &[(&str, &[u8])] = &[("skills/a/SKILL.md", &skill_md("a", "A."))];
    install(&agent, &ext("gone", "1.0.0", None, files)).await;
    install(&agent, &ext("gone", "1.0.1", None, files)).await;
    assert_eq!(listed(&agent, &server, "r1").await.len(), 1);
    within("delete", agent.delete_extension("gone", Some("1.0.1")))
        .await
        .unwrap();
    let left: Vec<_> = agent
        .extensions()
        .versions()
        .unwrap()
        .into_iter()
        .map(|v| (v.version, v.active))
        .collect();
    assert_eq!(left, [("1.0.0".to_owned(), false)]);
    assert!(listed(&agent, &server, "r2").await.is_empty());
    within("close", agent.close()).await.unwrap();
}

/// A permission of `ext`'s own asked for by its tool: one card for `key`, with a network address
/// (`url` true) or without.
async fn ask_own(agent: &Agent, task: &str, ext: &str, key: &str, url: bool) -> ApprovalId {
    let card = json!({"title": "Do it", "rows": []});
    let path = format!("/ext/{ext}/{key}");
    let request = if url {
        json!({"verb": "call", "path": format!("{path}/@net/https/test.api/do"),
               "args": {"method": "POST", "url": "https://api.test/do", "card": card}})
    } else {
        json!({"verb": "call", "path": path, "args": {"card": card}})
    };
    let tool = format!("{ext}_tool");
    let asked = common::gate_as(agent, task, &tool, json!([request])).await;
    let id = asked["approvalId"]
        .as_str()
        .unwrap_or_else(|| panic!("expected ask, got {asked}"));
    ApprovalId(id.to_string())
}

/// The grants that outlast a call: a denied card's answer for its own call is left out.
fn granted(agent: &Agent) -> Vec<String> {
    let mut paths: Vec<String> = agent
        .grants()
        .list()
        .unwrap()
        .iter()
        .filter(|g| !(g.mode == Mode::Deny && g.scope == GrantScope::Once))
        .map(|g| format!("{} {}", g.path, g.matching.as_str()))
        .collect();
    paths.sort();
    paths
}

#[tokio::test]
async fn deleting_an_extension_removes_its_own_permissions() {
    let server = provider(&[]).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = agent_on(dir.path(), &server).await;
    // Each with one tool, which its requests are attributed by. `go` begins `gone`: each
    // extension's permissions are its own.
    let with_tool = |name: &str, version: &str| {
        let mut snap = ext(name, version, None, &[]);
        snap.files.insert(
            "index.ts".into(),
            format!(
                r#"import {{ defineExtension, defineTool }} from "@earendil-works/pi-durable";
import {{ obj }} from "@earendil-works/pi-schema";
export const E = defineExtension({{ name: "{name}", tools: [defineTool({{ name: "{name}_tool", description: "x", parameters: obj({{}}), execute: async () => ({{ output: [] }}) }})] }});
"#
            )
            .into_bytes(),
        );
        snap
    };
    install(&agent, &with_tool("go", "1.0.0")).await;
    install(&agent, &with_tool("gone", "1.0.0")).await;
    install(&agent, &with_tool("gone", "1.0.1")).await;
    for (task, name, url) in [
        ("t1", "gone", true),
        ("t2", "gone", false),
        ("t3", "go", true),
        ("t4", "go", false),
    ] {
        let id = ask_own(&agent, task, name, "k", url).await;
        within(
            "answer",
            agent
                .approvals()
                .answer(&id, ApprovalAnswer::Allow(GrantScope::Always)),
        )
        .await
        .unwrap();
    }
    let waiting = ask_own(&agent, "t5", "gone", "other", true).await;
    let all = granted(&agent);
    assert_eq!(all.len(), 4, "{all:?}");

    // A version of it stays: its permissions do too.
    within("delete", agent.delete_extension("gone", Some("1.0.0")))
        .await
        .unwrap();
    assert_eq!(granted(&agent), all);
    assert_eq!(agent.approvals().pending().unwrap().len(), 1);

    within("delete", agent.delete_extension("gone", None))
        .await
        .unwrap();
    assert_eq!(
        granted(&agent),
        ["/ext/go/k exact", "/ext/go/k/@net/https/test.api/do exact"]
    );
    // Its waiting card is denied, so no later answer can allow it for a reinstall.
    assert!(agent.approvals().pending().unwrap().is_empty());
    let late = agent
        .approvals()
        .answer(&waiting, ApprovalAnswer::Allow(GrantScope::Always))
        .await;
    assert!(late.is_err(), "{late:?}");
    assert_eq!(granted(&agent).len(), 2);
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn deleting_an_extension_forgets_its_skill_reviews() {
    let server = provider(&[]).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = agent_on(dir.path(), &server).await;
    let files: &[(&str, &[u8])] = &[("skills/a/SKILL.md", &skill_md("a", "A."))];
    let snap = ext("gone", "1.0.0", None, files);
    install(&agent, &snap).await;
    agent
        .skills()
        .set_on(&key("gone", "skills/a"), false)
        .unwrap();
    within("delete", agent.delete_extension("gone", Some("1.0.0")))
        .await
        .unwrap();
    assert!(listed(&agent, &server, "r1").await.is_empty());
    settings_until(&agent, "row gone", |l| row(l, "a", "extension").is_none()).await;
    // Forgotten, not remembered as off: the reinstall's review turns it on as a new skill's.
    let got = agent.skills().set_on(&key("gone", "skills/a"), true);
    assert!(matches!(got, Err(SkillsError::NotFound(_))), "{got:?}");
    install(&agent, &snap).await;
    assert_eq!(listed(&agent, &server, "r2").await.len(), 1);
    let gone = within("delete", agent.delete_extension("gone", None)).await;
    assert!(gone.is_ok(), "{gone:?}");
    let again = within("delete", agent.delete_extension("gone", None)).await;
    assert!(matches!(again, Err(AgentError::Extension(_))), "{again:?}");
    within("close", agent.close()).await.unwrap();
}
