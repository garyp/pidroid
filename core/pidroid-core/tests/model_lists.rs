//! Background work of a conversation whose provider fetches its model list (the Tinfoil built-in, and at the end the
//! provider of an installed extension): a scheduled run and a run resumed by a fresh start wait for the list, a failed
//! fetch is tried again, and the list stored by an earlier start serves while the phone is offline. No Tinfoil enclave is
//! attested here: a run that got past the model lookup ends with the enclave's error, one that did not with "is not
//! available".

use crate::common;
use crate::common::ByKind;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{config_without_key, inline, install, script, test_config, within, Answers, TEST_KEY};
use pidroid_core::agent::{Agent, AgentConfig, SubmitOutcome};
use pidroid_core::app::{App, AppConfig, AppError, AppStatus};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::path::{schedule_runs, schedules, Verb};
use pidroid_core::broker::{ApprovalAnswer, ApprovalId, GrantScope, GrantSpec};
use pidroid_core::waker::RecordingPlatform;
use serde_json::json;
use test_support::{ScriptedServer, Step};

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const LIST: &str = r#"{"data":[{"id":"m1","name":"M1","type":"chat","context_window":100000,"tool_calling":true}]}"#;
const LIST_PATH: &str = "/v1/models";
const ATTESTATION: &str = "/.well-known/tinfoil-attestation";
/// What a run that reached the provider ends with here.
const REACHED: &str = "Could not check the Tinfoil enclave";

/// The model list, after `delay`.
fn list(delay: Duration) -> Vec<Step> {
    vec![
        Step::Status(200),
        Step::Header("content-type", "application/json".into()),
        Step::Sleep(delay),
        Step::Chunk(LIST.into()),
        Step::End,
    ]
}

fn unavailable() -> Vec<Step> {
    vec![Step::Status(503), Step::End]
}

/// Tinfoil's origin: `lists` answer the model list in order (the last one again and again), `attestation` the enclave's
/// document.
async fn tinfoil(lists: Vec<Vec<Step>>, attestation: Vec<Step>) -> ScriptedServer {
    ScriptedServer::start(vec![(LIST_PATH, lists), (ATTESTATION, vec![attestation])]).await
}

fn asked(server: &ScriptedServer, path: &str) -> usize {
    server.requests().iter().filter(|r| r.path == path).count()
}

async fn start(mut cfg: AgentConfig, tinfoil: &ScriptedServer) -> Arc<App> {
    cfg.origin_rewrites
        .push(("https://inference.tinfoil.sh".into(), tinfoil.origin()));
    let app = App::new(AppConfig {
        tick: Duration::from_millis(100),
        ..AppConfig::new(cfg, RecordingPlatform::new())
    });
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

/// Stores a Tinfoil key and puts `conversation` on its model.
async fn use_tinfoil(app: &Arc<App>, conversation: &str) {
    within("key", app.set_provider_key("ext-tinfoil", TEST_KEY))
        .await
        .unwrap();
    within("list", async {
        while !listed(app).await {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    within(
        "configure",
        app.configure_conversation(conversation, "ext-tinfoil", "m1", "off"),
    )
    .await
    .unwrap();
}

/// Whether the model picker lists Tinfoil's model.
async fn listed(app: &App) -> bool {
    let models = within("models", app.models()).await.unwrap();
    models
        .iter()
        .any(|m| m.provider == "ext-tinfoil" && m.id == "m1")
}

/// Removes the stored model lists, as in an install that never fetched one.
fn forget_lists(dir: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(dir.join(format!("db/models.db{suffix}")));
    }
}

/// What the run of the conversation shown failed with: an answer's error row, or the failure of a run that got no
/// answer.
async fn first_error(app: &App) -> String {
    let shown = app.watch_conversation();
    let live = app.watch_live();
    tokio::time::timeout(Duration::from_secs(90), async {
        loop {
            let row = shown.borrow().items.iter().find_map(|i| i.error.clone());
            if let Some(error) = row.or_else(|| live.borrow().failure.clone()) {
                return error;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the run ends")
}

/// A data directory whose conversation has a run on Tinfoil's model that the app's stop interrupted.
async fn interrupted_run() -> (tempfile::TempDir, ScriptedServer) {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let hung = vec![Step::Sleep(Duration::from_secs(600)), Step::End];
    let first = tinfoil(vec![list(Duration::ZERO)], hung).await;
    let app = start(test_config(dir.path(), &model.origin()), &first).await;
    within("first", app.submit_text("hi", vec![]))
        .await
        .unwrap();
    use_tinfoil(&app, &app.selected_conversation().unwrap()).await;
    let sender = app.clone();
    let send = tokio::spawn(async move { sender.submit_text("go on", vec![]).await });
    within("request", async {
        while asked(&first, ATTESTATION) == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    // The stop waits for calls in flight; this one would last as long as the run.
    send.abort();
    let _ = send.await;
    within("shutdown", app.shutdown()).await.unwrap();
    (dir, model)
}

/// A resumed run waits for a list that is slow, and for one whose first fetches fail.
#[tokio::test(flavor = "multi_thread")]
async fn a_resumed_run_waits_for_the_model_list() {
    for lists in [
        vec![list(Duration::from_secs(3))],
        vec![unavailable(), unavailable(), list(Duration::ZERO)],
    ] {
        let (dir, model) = interrupted_run().await;
        forget_lists(dir.path());
        let tinfoil = tinfoil(lists, unavailable()).await;
        let app = start(config_without_key(dir.path(), &model.origin()), &tinfoil).await;
        let error = first_error(&app).await;
        assert!(error.contains(REACHED), "{error}");
        within("shutdown", app.shutdown()).await.unwrap();
    }
}

/// Offline, the list an earlier start stored serves at once, for the run and for the model picker.
#[tokio::test(flavor = "multi_thread")]
async fn a_resumed_run_uses_the_stored_list_offline() {
    let (dir, model) = interrupted_run().await;
    let tinfoil = tinfoil(vec![unavailable()], unavailable()).await;
    let app = start(config_without_key(dir.path(), &model.origin()), &tinfoil).await;
    assert!(listed(&app).await);
    let error = first_error(&app).await;
    assert!(error.contains(REACHED), "{error}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// With no list for longer than the wait, the run ends saying so; Retry fetches the list again and goes on.
#[tokio::test(flavor = "multi_thread")]
async fn retry_fetches_a_list_that_kept_failing() {
    let (dir, model) = interrupted_run().await;
    forget_lists(dir.path());
    // A start's fetch and its four further tries.
    let mut lists: Vec<_> = (0..5).map(|_| unavailable()).collect();
    lists.push(list(Duration::ZERO));
    let tinfoil = tinfoil(lists, unavailable()).await;
    let app = start(config_without_key(dir.path(), &model.origin()), &tinfoil).await;
    let error = first_error(&app).await;
    assert!(error.contains("is not available"), "{error}");
    within("tries", async {
        while asked(&tinfoil, LIST_PATH) < 5 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        // The fifth answer ends the tries.
        tokio::time::sleep(Duration::from_millis(500)).await;
    })
    .await;
    assert_eq!(asked(&tinfoil, ATTESTATION), 0);
    let conversation = app.selected_conversation().unwrap();
    let retried = within("retry", app.retry_conversation(&conversation)).await;
    assert!(
        !matches!(retried, Err(AppError::ModelUnavailable { .. })),
        "{retried:?}"
    );
    assert!(asked(&tinfoil, ATTESTATION) > 0, "{retried:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A scheduled run that falls due while the app is stopped, on a provider other than the default model's, whose list
/// takes a few seconds in the start the alarm makes.
#[tokio::test(flavor = "multi_thread")]
async fn a_scheduled_run_waits_for_the_model_list() {
    let dir = tempfile::tempdir().unwrap();
    let run = json!({"label": "Brief", "prompt": "write the brief", "after": "1m"});
    let create = common::tool_call_sse("schedule_create", &run);
    let answers = [HELLO, create.as_str(), HELLO];
    let model = ScriptedServer::start(vec![(
        "/v1/messages",
        answers.iter().map(|a| script(a)).collect(),
    )])
    .await;
    let first = tinfoil(vec![list(Duration::ZERO)], unavailable()).await;
    let app = start(test_config(dir.path(), &model.origin()), &first).await;
    within("first", app.submit_text("hi", vec![]))
        .await
        .unwrap();
    let conversation = app.selected_conversation().unwrap();
    let id = conversation.clone();
    app.with_agent(async move |a| {
        for path in [schedules(&id).unwrap(), schedule_runs(&id).unwrap()] {
            a.grants()
                .set(GrantSpec {
                    conversation: Some(id.clone()),
                    ..common::spec(Verb::Write, path, Mode::Allow, GrantScope::Conversation)
                })
                .unwrap();
        }
    })
    .await
    .unwrap();
    within("schedule", app.submit_text("brief me later", vec![]))
        .await
        .unwrap();
    let made = Instant::now();
    use_tinfoil(&app, &conversation).await;
    within("shutdown", app.shutdown()).await.unwrap();
    forget_lists(dir.path());
    tokio::time::sleep(Duration::from_secs(62).saturating_sub(made.elapsed())).await;

    let tinfoil = tinfoil(vec![list(Duration::from_secs(3))], unavailable()).await;
    let app = start(config_without_key(dir.path(), &model.origin()), &tinfoil).await;
    let error = first_error(&app).await;
    assert!(error.contains(REACHED), "{error}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The origin of the installed extension's provider `ext-acme`, and what its chat endpoint ends every run with.
const ACME: &str = "https://acme.test";
const ACME_REFUSAL: &str = "acme refused this request";

/// An extension as a user installs one, with a keyless provider that fetches its model list.
fn acme() -> pidroid_core::ext::Snapshot {
    let mut snap = inline(
        "acme",
        r#"
import { createProvider } from "@earendil-works/pi-ai/models";
import { openAICompletionsApi } from "@earendil-works/pi-ai/api/openai-completions.lazy";
import { definePiDroidExtension } from "pidroid:extension";
import { providerFetch } from "pidroid:model";

const baseUrl = "https://acme.test/v1";
const acme = createProvider({
  id: "ext-acme",
  name: "Acme",
  baseUrl,
  auth: { apiKey: { name: "Acme", resolve: async () => ({ auth: { apiKey: "keyless", headers: { Authorization: null } } }) } },
  models: [],
  fetchModels: async ({ signal }) => {
    const response = await providerFetch("ext-acme")(`${baseUrl}/models`, { signal });
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    return (await response.json()).data.map(({ id }: { id: string }) => ({
      id, name: id, api: "openai-completions", provider: "ext-acme", baseUrl, reasoning: false, input: ["text"],
      cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 }, contextWindow: 100000, maxTokens: 1000,
      headers: { "x-pidroid-provider": "ext-acme" },
    }));
  },
  api: openAICompletionsApi(),
});
export default definePiDroidExtension({ name: "acme", providers: [{ ...acme, refreshModelsAuth: "configured" }] });
"#,
    );
    let pkg = json!({
        "name": "acme",
        "version": "1.0.0",
        "pidroid": {
            "extensions": ["./index.ts"],
            "test": "./test.ts",
            "providers": {"ext-acme": {"name": "Acme", "origins": [{"origin": ACME}]}},
        },
    });
    snap.files
        .insert("package.json".into(), serde_json::to_vec(&pkg).unwrap());
    snap
}

/// `cfg` started with `ext-acme`'s origin at `acme`.
async fn start_acme(mut cfg: AgentConfig, acme: &ScriptedServer) -> Arc<App> {
    cfg.origin_rewrites.push((ACME.into(), acme.origin()));
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

const CHAT: &str = "/v1/chat/completions";

fn refusal() -> Vec<Step> {
    vec![
        Step::Status(400),
        Step::Header("content-type", "application/json".into()),
        Step::Chunk(format!(r#"{{"error":{{"message":"{ACME_REFUSAL}"}}}}"#).into()),
        Step::End,
    ]
}

/// How a run on `ext-acme`'s model stands when the app stops: its request to the model unanswered, or parked on the
/// user.
#[derive(PartialEq)]
enum StoppedWhile {
    Asking,
    Parked,
}

/// A data directory with extension `acme` installed, whose conversation has a run on `ext-acme`'s model, answered with
/// `chat`, that the app's stop interrupted.
async fn interrupted_acme_run(
    chat: Vec<Step>,
    stopped: StoppedWhile,
) -> (tempfile::TempDir, ScriptedServer) {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[acme()]);
    let model = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let first = ScriptedServer::start(vec![
        (LIST_PATH, vec![list(Duration::ZERO)]),
        (CHAT, vec![chat]),
    ])
    .await;
    let app = start_acme(test_config(dir.path(), &model.origin()), &first).await;
    within("first", app.submit_text("hi", vec![]))
        .await
        .unwrap();
    let conversation = app.selected_conversation().unwrap();
    within(
        "configure",
        app.configure_conversation(&conversation, "ext-acme", "m1", "off"),
    )
    .await
    .unwrap();
    let sender = app.clone();
    let send = tokio::spawn(async move { sender.submit_text("go on", vec![]).await });
    if stopped == StoppedWhile::Parked {
        // Answered once the calls are stored asleep, so the next start finds them so.
        let sent = within("park", send).await.unwrap();
        assert_eq!(sent.unwrap(), SubmitOutcome::Parked);
    } else {
        within("request", async {
            while asked(&first, CHAT) == 0 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        // The stop waits for calls in flight; this one would last as long as the run.
        send.abort();
        let _ = send.await;
    }
    within("shutdown", app.shutdown()).await.unwrap();
    (dir, model)
}

/// The same holds for any provider that fetches its list: a run on an installed extension's provider, cut off by a stop,
/// goes on when its list is slow, comes after failed fetches, or is the stored one of a phone that is offline.
#[tokio::test(flavor = "multi_thread")]
async fn a_resumed_run_waits_for_an_installed_extensions_model_list() {
    for (stored, lists) in [
        (false, vec![list(Duration::from_secs(3))]),
        (
            false,
            vec![unavailable(), unavailable(), list(Duration::ZERO)],
        ),
        (true, vec![unavailable()]),
    ] {
        let hung = vec![Step::Sleep(Duration::from_secs(600)), Step::End];
        let (dir, model) = interrupted_acme_run(hung, StoppedWhile::Asking).await;
        if !stored {
            forget_lists(dir.path());
        }
        let next = ScriptedServer::start(vec![(LIST_PATH, lists), (CHAT, vec![refusal()])]).await;
        let app = start_acme(config_without_key(dir.path(), &model.origin()), &next).await;
        let error = first_error(&app).await;
        assert!(error.contains(ACME_REFUSAL), "{error}");
        within("shutdown", app.shutdown()).await.unwrap();
    }
}

/// A model's reply that calls `tools` (each a name and its arguments).
fn calling(tools: &[(&str, serde_json::Value)]) -> Vec<Step> {
    let calls: Vec<_> = tools
        .iter()
        .enumerate()
        .map(|(i, (name, arguments))| {
            json!({"index": i, "id": format!("c{i}"), "type": "function",
                "function": {"name": name, "arguments": arguments.to_string()}})
        })
        .collect();
    let chunk = |delta: serde_json::Value, end: Option<&str>| {
        let choice = json!({"index": 0, "delta": delta, "finish_reason": end});
        let event = json!({"id": "1", "object": "chat.completion.chunk", "model": "m1", "choices": [choice]});
        Step::Chunk(format!("data: {event}\n\n").into())
    };
    vec![
        Step::Status(200),
        Step::Header("content-type", "text/event-stream".into()),
        chunk(json!({"role": "assistant", "tool_calls": calls}), None),
        chunk(json!({}), Some("tool_calls")),
        Step::Chunk("data: [DONE]\n\n".into()),
        Step::End,
    ]
}

/// A start of `dir`, whose turn waits on the user, with a list that fails until a start's five tries are over. The start
/// does not wait for that list: nothing can run before the user answers.
async fn start_with_no_list(dir: &Path, model: &ScriptedServer) -> (Arc<App>, ScriptedServer) {
    forget_lists(dir);
    let mut lists: Vec<_> = (0..5).map(|_| unavailable()).collect();
    lists.push(list(Duration::ZERO));
    let next = ScriptedServer::start(vec![(LIST_PATH, lists), (CHAT, vec![refusal()])]).await;
    let began = Instant::now();
    let app = start_acme(config_without_key(dir, &model.origin()), &next).await;
    let took = began.elapsed();
    assert!(took < Duration::from_secs(8), "the start took {took:?}");
    // With the UI open the agent stays up while it waits on the user, so the answer reaches this same runtime.
    app.set_ui_visible(true);
    within("tries", async {
        while asked(&next, LIST_PATH) < 5 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        // The fifth answer ends the tries.
        tokio::time::sleep(Duration::from_millis(500)).await;
    })
    .await;
    assert_eq!(asked(&next, CHAT), 0);
    (app, next)
}

fn write_call(path: &str) -> (&'static str, serde_json::Value) {
    ("write", json!({"path": path, "content": "hi"}))
}

/// A call parked on its card in a start whose list never came: the user's answer, given once the network is back, fetches
/// the list before the run goes on.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_waits_for_the_model_list() {
    let chat = calling(&[write_call("/files/notes.md")]);
    let (dir, model) = interrupted_acme_run(chat, StoppedWhile::Parked).await;
    let (app, _next) = start_with_no_list(dir.path(), &model).await;
    let mut inbox = app.watch_inbox();
    let shown = within("card", inbox.wait_for(|i| !i.approvals().is_empty()))
        .await
        .unwrap()
        .clone();
    let id = &shown.approvals()[0].id;
    within(
        "answer",
        app.answer_approval(id, ApprovalAnswer::Allow(GrantScope::Once)),
    )
    .await
    .unwrap();
    let error = first_error(&app).await;
    assert!(error.contains(ACME_REFUSAL), "{error}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The same for the answer to a dialog of `ask_user`, which wakes its call by another way.
#[tokio::test(flavor = "multi_thread")]
async fn an_answered_dialog_waits_for_the_model_list() {
    let ask = json!({"question": "Which colour?", "options": ["red", "green"]});
    let chat = calling(&[("ask_user", ask)]);
    let (dir, model) = interrupted_acme_run(chat, StoppedWhile::Parked).await;
    let (app, _next) = start_with_no_list(dir.path(), &model).await;
    let mut inbox = app.watch_inbox();
    let shown = within("dialog", inbox.wait_for(|i| !i.dialogs().is_empty()))
        .await
        .unwrap()
        .clone();
    let dialogs = shown.dialogs();
    let id = &dialogs[0].dialog.as_ref().unwrap().run_id;
    let choice =
        json!({"name": "choose", "context": {"index": 1}, "sourceComponentId": "option_1"});
    within("answer", app.answer_custom_input(id, 1, Some(choice)))
        .await
        .unwrap();
    let error = first_error(&app).await;
    assert!(error.contains(ACME_REFUSAL), "{error}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Answers recorded while no runtime ran share one wait in the next start, however many there are.
#[tokio::test(flavor = "multi_thread")]
async fn a_start_waits_once_for_all_its_answers() {
    let paths = ["/files/a.md", "/files/b.md", "/files/c.md"];
    let chat = calling(&paths.map(write_call));
    let (dir, model) = interrupted_acme_run(chat, StoppedWhile::Parked).await;
    let hung = || vec![Step::Sleep(Duration::from_secs(600)), Step::End];
    let next = ScriptedServer::start(vec![(LIST_PATH, vec![hung()])]).await;
    let app = start_acme(config_without_key(dir.path(), &model.origin()), &next).await;
    let mut inbox = app.watch_inbox();
    let shown = within(
        "cards",
        inbox.wait_for(|i| i.approvals().len() == paths.len()),
    )
    .await
    .unwrap()
    .clone();
    let channel = app.with_agent(async |a| a.approvals()).await.unwrap();
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);
    for card in &shown.approvals() {
        let id = ApprovalId(card.id.clone());
        let answer = ApprovalAnswer::Allow(GrantScope::Once);
        channel.answer(&id, answer).await.unwrap();
    }
    drop(channel);

    forget_lists(dir.path());
    let began = Instant::now();
    let app = start_acme(config_without_key(dir.path(), &model.origin()), &next).await;
    let took = began.elapsed();
    assert!(took >= Duration::from_secs(9), "no wait: {took:?}");
    assert!(
        took < Duration::from_secs(19),
        "more than one wait: {took:?}"
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Work the awake cap held waits for its model when the cap lifts: hours may have passed since the start's wait.
#[tokio::test(flavor = "multi_thread")]
async fn work_held_by_the_awake_cap_waits_for_the_model_list() {
    let hung = vec![Step::Sleep(Duration::from_secs(600)), Step::End];
    let (dir, model) = interrupted_acme_run(hung, StoppedWhile::Asking).await;
    forget_lists(dir.path());
    let mut lists: Vec<_> = (0..5).map(|_| unavailable()).collect();
    lists.push(list(Duration::ZERO));
    let next = ScriptedServer::start(vec![(LIST_PATH, lists), (CHAT, vec![refusal()])]).await;
    let mut cfg = config_without_key(dir.path(), &model.origin());
    cfg.origin_rewrites.push((ACME.into(), next.origin()));
    let agent = within("start", Agent::start(cfg)).await.unwrap();
    agent.set_scheduling_paused(true).await.unwrap();
    within("tries", async {
        while asked(&next, LIST_PATH) < 5 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        // The fifth answer ends the tries.
        tokio::time::sleep(Duration::from_millis(500)).await;
    })
    .await;
    assert_eq!(asked(&next, CHAT), 0);
    agent.set_scheduling_paused(false).await.unwrap();
    within("resume", agent.resume()).await.unwrap();
    assert!(asked(&next, CHAT) > 0);
    within("shutdown", agent.close()).await.unwrap();
}
