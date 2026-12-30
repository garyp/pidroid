//! Extensions written for an older PiDroid (spec
//! docs/superpowers/specs/2026-12-27-extension-objects-design.md §4.5): one that registers by
//! calls or named exports is turned off with a notice saying to have it updated, never loaded
//! with parts missing, and the assistant can rewrite it. A tool-only one keeps working.
//! `fixtures/ext/oldstyle-2.4.0/` holds extensions as PiDroid 2.4.0 took them.

use crate::common;
use crate::common::review::answer;
use crate::common::ByKind;

use common::{install, script, test_config, tool_calls_sse, within};

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::datadir::DataDir;
use pidroid_core::ext::{read_draft, ExtensionStore, ExtensionVersion, Snapshot};
use pidroid_core::policy::PolicyStore;
use pidroid_core::runtime::Message;
use pidroid_core::ui::api::types::UiInbox;
use pidroid_core::ui_slots::SlotEntry;
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use test_support::ScriptedServer;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
/// The extensions of `fixtures/ext/oldstyle-2.4.0/` whose code is in an old form, one for each.
const OLD: [&str; 4] = ["plan-notes", "provider", "permissions", "top-slot"];
/// The ones whose manifest is: a request template with `always_ask`, and a `named:` declaration,
/// each with what an installed version of this build's takes instead and the field the refusal
/// names.
const OLD_MANIFESTS: [(&str, &str, &str, &str); 2] = [
    (
        "always-ask",
        r#""always_ask": true, "#,
        "",
        "pidroid.capabilities.relay[0].args.always_ask",
    ),
    (
        "named",
        r#""named:replace-site""#,
        r#""call /ext/named/replace-site""#,
        "pidroid.declares.publish",
    ),
];
/// The one that only imports what PiDroid no longer gives.
const OLD_IMPORT: &str = "redact-title";

fn reason(name: &str) -> String {
    format!("{name} was written for an older PiDroid. Ask the assistant to update it.")
}

fn fixture(path: &str) -> Snapshot {
    read_draft(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/ext")
            .join(path),
    )
    .unwrap()
}

fn old(name: &str) -> Snapshot {
    fixture(&format!("oldstyle-2.4.0/{name}"))
}

/// Installs `snaps` active, as tested before an app update: under an earlier build's tests
/// stamp.
fn installed_before_update(dir: &Path, snaps: &[Snapshot]) {
    // This build stages no manifest in an old form: the version goes in in this build's form,
    // then its files and its row become what the older PiDroid stored.
    let stageable = |snap: &Snapshot| {
        let mut snap = snap.clone();
        let json = snap.files.get_mut("package.json").unwrap();
        let text = String::from_utf8(json.clone()).unwrap();
        *json = OLD_MANIFESTS
            .iter()
            .fold(text, |text, (_, from, to, _)| text.replace(from, to))
            .into_bytes();
        snap
    };
    install(dir, &snaps.iter().map(stageable).collect::<Vec<_>>());
    let data = Arc::new(DataDir::open(dir.to_path_buf()).unwrap());
    let policy = PolicyStore::in_data_dir(data.clone()).unwrap();
    let store = ExtensionStore::new(data, policy.clone()).unwrap();
    for snap in snaps.iter().filter(|s| stageable(s) != **s) {
        let json = &snap.files["package.json"];
        let manifest: Value = serde_json::from_slice(json).unwrap();
        let (name, version) = (&manifest["name"], &manifest["version"]);
        let (name, version) = (name.as_str().unwrap(), version.as_str().unwrap());
        let file = format!("vfs/extensions/{name}/{version}/package.json");
        std::fs::write(dir.join(file), json).unwrap();
        let digest: String = snap.digest().iter().map(|b| format!("{b:02x}")).collect();
        let json = std::str::from_utf8(json).unwrap().replace('\'', "''");
        policy
            .execute_for_test(&format!(
                "UPDATE extensions SET digest = '{digest}', manifest_json = '{json}' \
                 WHERE name = '{name}'"
            ))
            .unwrap();
    }
    for v in store.versions().unwrap() {
        store.set_tests_stamp(&v.name, &v.version, "old").unwrap();
    }
}

/// An app over `dir` whose re-test pass has finished, with `turns` as the model's answers.
async fn running(dir: &Path, turns: Vec<String>) -> (Arc<App>, ScriptedServer) {
    let scripts = turns.iter().map(|t| script(t)).collect();
    let server = ScriptedServer::start(vec![("/v1/messages", scripts)]).await;
    let app = App::new(AppConfig::new(
        test_config(dir, &server.origin()),
        RecordingPlatform::new(),
    ));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    within(
        "the re-tests",
        app.with_agent(async |a| a.debug_retests_done().await),
    )
    .await
    .unwrap();
    (app, server)
}

async fn versions(app: &App) -> Vec<ExtensionVersion> {
    app.with_agent(async |a| a.extensions().versions().unwrap())
        .await
        .unwrap()
}

async fn tool_results(app: &App) -> Vec<String> {
    let out = app
        .with_agent(async |a| a.debug_call("agent", "debugToolResults", "[]").await)
        .await
        .unwrap()
        .unwrap();
    serde_json::from_str(&out).unwrap()
}

async fn inbox_until(app: &App, ok: impl Fn(&UiInbox) -> bool) -> Arc<UiInbox> {
    let mut rx = app.watch_inbox();
    let seen = within("the Inbox", rx.wait_for(|i| ok(i)))
        .await
        .unwrap()
        .clone();
    seen
}

/// `ext_edit` as `edit_extension` calls it.
async fn edit(app: &App, name: &str) -> Result<Value, String> {
    let args = json!({"name": name, "ext": "extension-install", "replace": true});
    app.with_agent(async |a| {
        a.debug_host_call("ext_edit", Message::json(args.to_string()))
            .await
            .map(|m| serde_json::from_str(&m.json).unwrap())
    })
    .await
    .unwrap()
}

fn draft(dir: &Path, name: &str) -> PathBuf {
    dir.join("vfs/workspace/ext-drafts").join(name)
}

/// Writes the bundled example `plan-notes`, at `version`, over its draft.
fn write_new_plan_notes(dir: &Path, version: &str) {
    let example = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../runtime-js/agent-docs/examples/extensions/plan-notes");
    let draft = draft(dir, "plan-notes");
    std::fs::create_dir_all(&draft).unwrap();
    for file in ["package.json", "index.ts", "test.ts"] {
        let text = std::fs::read_to_string(example.join(file)).unwrap();
        let text = text.replace(
            r#""version": "1.0.0""#,
            &format!(r#""version": "{version}""#),
        );
        std::fs::write(draft.join(file), text).unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn old_style_extensions_are_turned_off_after_update() {
    let dir = tempfile::tempdir().unwrap();
    let all = || {
        OLD.into_iter()
            .chain(OLD_MANIFESTS.map(|m| m.0))
            .chain([OLD_IMPORT])
    };
    let mut snaps: Vec<Snapshot> = all().map(old).collect();
    snaps.push(fixture("greeter"));
    installed_before_update(dir.path(), &snaps);
    let greet = tool_calls_sse(&[(
        "greet",
        json!({"name": "Ada", "path": "/workspace/hello.txt"}),
    )]);
    let (app, _server) = running(dir.path(), vec![greet, HELLO.to_string()]).await;

    let versions = versions(&app).await;
    for name in all() {
        let v = versions.iter().find(|v| v.name == name).unwrap();
        assert!(!v.active, "{name}");
        assert_eq!(
            v.load_error.as_deref(),
            Some(reason(name).as_str()),
            "{name}"
        );
    }
    let inbox = inbox_until(&app, |i| i.notices.len() == all().count()).await;
    for name in all() {
        let notice = inbox.notices.iter().find(|n| n.body == reason(name));
        let notice = notice.unwrap_or_else(|| panic!("no notice for {name}: {inbox:?}"));
        assert_eq!(notice.title, "An extension was turned off");
    }
    // The tool-only one is on, and its tool runs.
    let greeter = versions.iter().find(|v| v.name == "greeter").unwrap();
    assert!(
        greeter.active && greeter.load_error.is_none(),
        "{greeter:?}"
    );
    within("greet", app.submit_text("greet Ada", vec![]))
        .await
        .unwrap();
    assert_eq!(tool_results(&app).await.pop().unwrap(), "Hello, Ada!");
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_old_style_extension_is_rewritten_and_turned_on_again() {
    let dir = tempfile::tempdir().unwrap();
    installed_before_update(dir.path(), &[old("plan-notes")]);
    let propose = tool_calls_sse(&[("propose_extension", json!({"name": "plan-notes"}))]);
    let (app, _server) = running(dir.path(), vec![propose, HELLO.to_string()]).await;

    // Off, and still editable: the draft is what was installed.
    assert_eq!(edit(&app, "plan-notes").await.unwrap()["version"], "1.0.0");
    assert_eq!(
        read_draft(&draft(dir.path(), "plan-notes")).unwrap(),
        old("plan-notes")
    );
    // **Use this version** says why again, leaves it editable and adds no second notice.
    let err = within(
        "use this version",
        app.set_extension_active("plan-notes".into(), Some("1.0.0".into())),
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains(&reason("plan-notes")), "{err}");
    assert_eq!(edit(&app, "plan-notes").await.unwrap()["version"], "1.0.0");
    assert!(app.extensions().await.unwrap()[0].needs_update);
    inbox_until(&app, |i| i.notices.len() == 1).await;
    write_new_plan_notes(dir.path(), "1.1.0");
    within("propose", app.submit_text("update it", vec![]))
        .await
        .unwrap();
    let inbox = inbox_until(&app, |i| i.reviews().len() == 1).await;
    // The card shows what changes from the version that is off.
    let digest = inbox.reviews()[0].diff_digest.clone();
    let diff = &app
        .with_agent(async |a| a.extensions().debug_card_diff(&digest))
        .await
        .unwrap();
    assert!(
        diff.starts_with("(Compared with 1.0.0, which is installed but off.)\n"),
        "{diff}"
    );
    assert!(
        diff.lines()
            .any(|l| l.starts_with("-") && l.contains("registerCommand")),
        "{diff}"
    );
    within("approve", answer(&app, inbox.reviews()[0].id.clone(), true))
        .await
        .unwrap();
    let versions = versions(&app).await;
    let new = versions.iter().find(|v| v.version == "1.1.0").unwrap();
    assert!(new.active && new.load_error.is_none(), "{new:?}");
    inbox_until(&app, |i| i.notices.is_empty()).await;
    within("the command list", async {
        while !app.commands().iter().any(|c| c.id == "plan-notes/plan") {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;

    // Turned off by the user, it is theirs to turn on again: the older, marked version is not
    // edited in its place.
    within("off", app.set_extension_active("plan-notes".into(), None))
        .await
        .unwrap();
    let err = edit(&app, "plan-notes").await.unwrap_err();
    assert!(err.starts_with("plan-notes is turned off"), "{err}");
    assert!(!app.extensions().await.unwrap()[0].needs_update);
    // Nor after a PiDroid update, when the newer version's tests are from an earlier build.
    app.with_agent(async |a| {
        a.extensions()
            .set_tests_stamp("plan-notes", "1.1.0", "old")
            .unwrap()
    })
    .await
    .unwrap();
    let err = edit(&app, "plan-notes").await.unwrap_err();
    assert!(err.starts_with("plan-notes is turned off"), "{err}");
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_an_old_style_extension_removes_its_notice() {
    let dir = tempfile::tempdir().unwrap();
    installed_before_update(dir.path(), &[old("plan-notes")]);
    let (app, _server) = running(dir.path(), vec![]).await;
    inbox_until(&app, |i| i.notices.len() == 1).await;
    within("delete", app.delete_extension("plan-notes".into(), None))
        .await
        .unwrap();
    inbox_until(&app, |i| i.notices.is_empty()).await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The sandbox refuses each old form, so a proposal never makes a card for one, and the agent
/// is told which field to use.
#[tokio::test(flavor = "multi_thread")]
async fn a_proposal_in_the_old_style_fails_its_tests_naming_the_field() {
    let dir = tempfile::tempdir().unwrap();
    for name in OLD {
        let draft = draft(dir.path(), name);
        std::fs::create_dir_all(&draft).unwrap();
        for (file, bytes) in &old(name).files {
            std::fs::write(draft.join(file), bytes).unwrap();
        }
    }
    let calls: Vec<_> = OLD
        .iter()
        .map(|name| ("propose_extension", json!({"name": name})))
        .collect();
    let (app, _server) = running(dir.path(), vec![tool_calls_sse(&calls), HELLO.to_string()]).await;
    within("propose", app.submit_text("propose them", vec![]))
        .await
        .unwrap();
    let results = tool_results(&app).await;
    // The calls run side by side, so their results come in any order: one names each field.
    let fields = ["`commands`", "`providers`", "`permissions`", "`slots`"];
    assert_eq!(results.len(), fields.len(), "{results:?}");
    for field in fields {
        let named = results
            .iter()
            .filter(|r| r.contains("old-style extension: ") && r.contains(field))
            .count();
        assert_eq!(named, 1, "{field}: {results:?}");
    }
    for result in &results {
        assert!(result.contains("so nothing was proposed"), "{result}");
    }
    assert!(app.watch_inbox().borrow().reviews().is_empty());
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A manifest in an old form is refused before any test, naming the field; an installed version with
/// one still reads, so the assistant can copy it and rewrite it.
#[tokio::test(flavor = "multi_thread")]
async fn a_manifest_in_the_old_style_is_refused_and_can_be_edited() {
    for (name, _, _, field) in OLD_MANIFESTS {
        let dir = tempfile::tempdir().unwrap();
        installed_before_update(dir.path(), &[old(name)]);
        let propose = tool_calls_sse(&[("propose_extension", json!({"name": name}))]);
        let (app, _server) = running(dir.path(), vec![propose, HELLO.to_string()]).await;
        assert_eq!(edit(&app, name).await.unwrap()["version"], "1.0.0");
        assert_eq!(read_draft(&draft(dir.path(), name)).unwrap(), old(name));
        within("propose", app.submit_text("propose it", vec![]))
            .await
            .unwrap();
        let result = tool_results(&app).await.pop().unwrap();
        assert!(
            result.contains(&format!("old-style extension: {field}")),
            "{result}"
        );
        assert!(app.watch_inbox().borrow().reviews().is_empty());
        within("shutdown", app.shutdown()).await.unwrap();
    }
}

/// The assistant rewrites a named permission from the guide's example alone, offline, and the
/// rewritten version passes its tests and is turned on.
#[tokio::test(flavor = "multi_thread")]
async fn a_named_permission_rewritten_from_the_guide_is_turned_on() {
    let dir = tempfile::tempdir().unwrap();
    installed_before_update(dir.path(), &[old("named")]);
    let propose = tool_calls_sse(&[("propose_extension", json!({"name": "named"}))]);
    let (app, _server) = running(dir.path(), vec![propose, HELLO.to_string()]).await;
    inbox_until(&app, |i| i.notices.len() == 1).await;
    assert_eq!(edit(&app, "named").await.unwrap()["version"], "1.0.0");
    let guide = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../runtime-js/agent-docs/docs/extensions.md"),
    )
    .unwrap();
    let new = guide
        .split_once("#### Updating a named permission")
        .expect("the guide's before-and-after example")
        .1;
    let new = new.split_once("**After**").expect("the new form").1;
    let block = |lang: &str| {
        let from = new.split_once(&format!("```{lang}\n")).unwrap().1;
        from.split_once("\n```").unwrap().0.to_owned()
    };
    let draft = draft(dir.path(), "named");
    let code = std::fs::read_to_string(draft.join("index.ts")).unwrap();
    // The example's permissions take the place of the old ones.
    let (head, tail) = code.split_once("const permissions").unwrap();
    let tail = &tail[tail.find("export const Publisher").unwrap()..];
    let head = head.replace(
        "import { namedRequest, type Declarations } from \"pidroid:permissions\";\n",
        "",
    );
    let code = format!("{head}{}\n\n{tail}", block("typescript"));
    std::fs::write(draft.join("index.ts"), code).unwrap();
    let manifest = std::fs::read_to_string(draft.join("package.json")).unwrap();
    let mut manifest: Value = serde_json::from_str(&manifest).unwrap();
    let pidroid: Value = serde_json::from_str(&format!("{{{}}}", block("json"))).unwrap();
    manifest["pidroid"]["declares"] = pidroid["pidroid"]["declares"].clone();
    manifest["version"] = json!("1.1.0");
    std::fs::write(draft.join("package.json"), manifest.to_string()).unwrap();
    within("propose", app.submit_text("update it", vec![]))
        .await
        .unwrap();
    let inbox = inbox_until(&app, |i| i.reviews().len() == 1).await;
    within("approve", answer(&app, inbox.reviews()[0].id.clone(), true))
        .await
        .unwrap();
    let versions = versions(&app).await;
    let new = versions.iter().find(|v| v.version == "1.1.0").unwrap();
    assert!(new.active && new.load_error.is_none(), "{new:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// An installed extension's object gives its commands and the surfaces every conversation
/// shows; a version whose module fails to load sets none.
#[tokio::test(flavor = "multi_thread")]
async fn an_installed_object_loads_with_its_commands_and_slots() {
    let object = |name: &str, tail: &str| {
        common::inline(
            name,
            &format!(
                r#"import {{ definePiDroidExtension }} from "pidroid:extension";
export default definePiDroidExtension({{
  name: "{name}",
  commands: {{ check: {{ description: "Check", handler: async () => {{}} }} }},
  slots: [{{ slot: "status", key: "seg", surface: {{ components: [{{ id: "root", component: "Text", text: "{name}" }}] }} }}],
}});
{tail}
"#
            ),
        )
    };
    let dir = tempfile::tempdir().unwrap();
    install(
        dir.path(),
        &[
            object("battery", ""),
            object("broken", r#"throw new Error("boom at load");"#),
        ],
    );
    let (app, _server) = running(dir.path(), vec![]).await;
    within("the command list", async {
        while app.commands().is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    let ids: Vec<String> = app.commands().into_iter().map(|c| c.id).collect();
    assert_eq!(ids, ["battery/check"]);
    let entries: Vec<SlotEntry> = app
        .with_agent(async |a| a.debug_surfaces().slots_for("1", &[]).unwrap())
        .await
        .unwrap();
    let of = |name: &str| entries.iter().find(|e| e.ext == name);
    assert_eq!(of("battery").unwrap().components[0]["text"], "battery");
    assert!(of("broken").is_none(), "{entries:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}
