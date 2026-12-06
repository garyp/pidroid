//! Phase 2g Task 1: the provider spike (spec "Task 1: the provider spike", C1, C15, C17; plan Decision 2), and from
//! Task 5 (C23) a streamed-text turn for every row of the generated table (`spike_each_row`).
//!
//! Each built-in provider row and a custom `openai-completions` provider (keyed and keyless) runs on the real runtime
//! (QuickJS, the fetch shim, Rust egress) against a loopback mock: `origin_rewrites` maps the row's origin to the mock,
//! the key `test-key` is bound to the row's header and origin, the runtime registers the provider with
//! `debugUseProviders` (the factory the bundle ships, or `customProvider`), and `net:<origin>` is granted so the
//! pre-2g single model origin does not matter. Every row is an ordinary row: the agent boots with the pre-2g provider
//! configuration (its boot gate still needs that key), then that key is removed for every other row, so a row passes
//! only on its own key and origin. Four turns per row: streamed text, a tool call and its result, an abort mid-stream,
//! and an image input when the row's model takes images. The SSE bodies are hand-written per API
//! (`tests/fixtures/providers/<api>/`, plan Decision 11: pi-ai 1.8.0 ships no test fixtures).
//!
//! `spike_each_row` runs one streamed-text turn per row and API of `builtin-table.json`, on the model
//! `builtin-models.json` lists for it (the first of that API in pi-ai's catalog), with the same key and audit checks.
//!
//! `spike_cold_boot_ms` measures cold boot (desktop `Agent::start` wall time from a fresh data directory, bytecode
//! bundle, median of 5) and prints it: a record, not a gate (C23, plan Decision 23).

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{builtin_rows, keyed_row, row_models, test_config, tool_results, within};
use pidroid_core::agent::Agent;
use pidroid_core::broker::capability::{Capability, Mode};
use pidroid_core::broker::{GrantScope, GrantSpec, Target};
use pidroid_core::models::AgentChoice;
use pidroid_core::policy::PolicyStore;
use pidroid_core::providers::custom::{CustomModel, CustomProvider};
use pidroid_core::providers::registry::Registry;
use pidroid_core::providers::{builtin, builtin_binding, secret_name};
use pidroid_core::secrets::ApiPreset;
use serde_json::json;
use test_support::{Recorded, ScriptedServer, Step};

/// The dummy key; never a real one.
const KEY: &str = common::TEST_KEY;

/// The answer text of every `text.sse` fixture.
const ANSWER: &str = "Spike answer.";

/// One API's wire shape in the mock: its SSE fixtures, what a request body holds when it carries a tool result, and
/// the path it posts to under a model's base URL (`{model}`: the model id).
struct Api {
    name: &'static str,
    text: &'static str,
    tool: &'static str,
    tool_result_marker: &'static str,
    suffix: &'static str,
}

const ANTHROPIC_MESSAGES: Api = Api {
    name: "anthropic-messages",
    text: include_str!("fixtures/providers/anthropic-messages/text.sse"),
    tool: include_str!("fixtures/providers/anthropic-messages/tool.sse"),
    tool_result_marker: "\"tool_result\"",
    suffix: "/v1/messages",
};
const OPENAI_COMPLETIONS: Api = Api {
    name: "openai-completions",
    text: include_str!("fixtures/providers/openai-completions/text.sse"),
    tool: include_str!("fixtures/providers/openai-completions/tool.sse"),
    tool_result_marker: "\"tool_call_id\":\"call_spike\"",
    suffix: "/chat/completions",
};
const OPENAI_RESPONSES: Api = Api {
    name: "openai-responses",
    text: include_str!("fixtures/providers/openai-responses/text.sse"),
    tool: include_str!("fixtures/providers/openai-responses/tool.sse"),
    tool_result_marker: "\"function_call_output\"",
    suffix: "/responses",
};
const MISTRAL_CONVERSATIONS: Api = Api {
    name: "mistral-conversations",
    text: include_str!("fixtures/providers/mistral-conversations/text.sse"),
    tool: include_str!("fixtures/providers/mistral-conversations/tool.sse"),
    tool_result_marker: "\"role\":\"tool\"",
    suffix: "/v1/chat/completions",
};
const GOOGLE_GENERATIVE_AI: Api = Api {
    name: "google-generative-ai",
    text: include_str!("fixtures/providers/google-generative-ai/text.sse"),
    tool: include_str!("fixtures/providers/google-generative-ai/tool.sse"),
    tool_result_marker: "\"functionResponse\"",
    suffix: "/models/{model}:streamGenerateContent",
};

/// Every API a row may ship with (the generator's `SUPPORTED_APIS`), each with its fixtures.
const APIS: &[&Api] = &[
    &ANTHROPIC_MESSAGES,
    &GOOGLE_GENERATIVE_AI,
    &MISTRAL_CONVERSATIONS,
    &OPENAI_COMPLETIONS,
    &OPENAI_RESPONSES,
];

fn api_named(name: &str) -> Option<&'static Api> {
    APIS.iter().copied().find(|a| a.name == name)
}

/// How the row authenticates.
#[derive(Clone, Copy)]
enum Auth {
    /// The key in `header`, after `prefix`, toward the row's origin; `env` is what pi-ai asks for it. `others`: the
    /// row's other header slots, where the key may go instead (pi-ai sends GitHub Copilot's `anthropic-messages` key
    /// as `authorization: Bearer`, `dist/api/anthropic-messages.js` `createClient`); never in two at once.
    Keyed {
        env: &'static str,
        header: &'static str,
        prefix: &'static str,
        others: &'static [(&'static str, &'static str)],
    },
    /// No key at all (a keyless custom provider).
    Keyless,
}

/// One spike row: a built-in provider (by pi-ai id) or the custom provider.
struct Row {
    /// The label in the results; for a built-in, the pi-ai provider id (with the API when one provider has two).
    label: &'static str,
    /// The pi-ai provider id `debugUseProviders` registers.
    provider: &'static str,
    /// The row's origin; `None`: the mock's own (a custom provider at `<mock>/v1`).
    origin: Option<&'static str>,
    auth: Auth,
    api: &'static Api,
    model: &'static str,
    /// The path the API posts to on the origin.
    path: &'static str,
    /// Whether `model` takes images in pi-ai's catalog (the image turn runs only then).
    images: bool,
    /// For the custom provider: its definition is built from the mock's origin.
    custom: bool,
}

const fn keyed(env: &'static str, header: &'static str, prefix: &'static str) -> Auth {
    Auth::Keyed {
        env,
        header,
        prefix,
        others: &[],
    }
}

/// Task 1's built-in rows (Google added back by Task 5, C23), alphabetical by name (display order only, C21),
/// OpenRouter twice, once per API (C1); then the custom provider, keyed and keyless. Every generated row also runs
/// `spike_each_row`.
const ROWS: &[Row] = &[
    Row {
        label: "anthropic",
        provider: "anthropic",
        origin: Some("https://api.anthropic.com"),
        auth: keyed("ANTHROPIC_API_KEY", "x-api-key", ""),
        api: &ANTHROPIC_MESSAGES,
        model: "claude-haiku-5-5",
        path: "/v1/messages",
        images: true,
        custom: false,
    },
    Row {
        label: "google",
        provider: "google",
        origin: Some("https://generativelanguage.googleapis.com"),
        auth: keyed("GEMINI_API_KEY", "x-goog-api-key", ""),
        api: &GOOGLE_GENERATIVE_AI,
        model: "gemini-2.5-flash",
        path: "/v1beta/models/gemini-2.5-flash:streamGenerateContent",
        images: true,
        custom: false,
    },
    Row {
        label: "groq",
        provider: "groq",
        origin: Some("https://api.groq.com"),
        auth: keyed("GROQ_API_KEY", "authorization", "Bearer "),
        api: &OPENAI_COMPLETIONS,
        model: "openai/gpt-oss-120b",
        path: "/openai/v1/chat/completions",
        images: false,
        custom: false,
    },
    Row {
        label: "mistral",
        provider: "mistral",
        origin: Some("https://api.mistral.ai"),
        auth: keyed("MISTRAL_API_KEY", "authorization", "Bearer "),
        api: &MISTRAL_CONVERSATIONS,
        model: "mistral-medium-latest",
        path: "/v1/chat/completions",
        images: true,
        custom: false,
    },
    Row {
        label: "openai",
        provider: "openai",
        origin: Some("https://api.openai.com"),
        auth: keyed("OPENAI_API_KEY", "authorization", "Bearer "),
        api: &OPENAI_RESPONSES,
        model: "gpt-6.2-sol",
        path: "/v1/responses",
        images: true,
        custom: false,
    },
    Row {
        label: "openrouter/anthropic-messages",
        provider: "openrouter",
        origin: Some("https://openrouter.ai"),
        auth: keyed("OPENROUTER_API_KEY", "x-api-key", ""),
        api: &ANTHROPIC_MESSAGES,
        model: "anthropic/claude-fable-5",
        path: "/api/v1/messages",
        images: true,
        custom: false,
    },
    Row {
        label: "openrouter/openai-completions",
        provider: "openrouter",
        origin: Some("https://openrouter.ai"),
        auth: keyed("OPENROUTER_API_KEY", "authorization", "Bearer "),
        api: &OPENAI_COMPLETIONS,
        model: "moonshotai/kimi-k2.7-code",
        path: "/api/v1/chat/completions",
        images: true,
        custom: false,
    },
    Row {
        label: "xai",
        provider: "xai",
        origin: Some("https://api.x.ai"),
        auth: keyed("XAI_API_KEY", "authorization", "Bearer "),
        api: &OPENAI_RESPONSES,
        model: "grok-4.7",
        path: "/v1/responses",
        images: true,
        custom: false,
    },
    Row {
        label: "custom-keyed",
        provider: "custom-spike",
        origin: None,
        auth: keyed(CUSTOM_ENV, "authorization", "Bearer "),
        api: &OPENAI_COMPLETIONS,
        model: "spike-model",
        path: "/v1/chat/completions",
        images: true,
        custom: true,
    },
    Row {
        label: "custom-keyless",
        provider: "custom-spike",
        origin: None,
        auth: Auth::Keyless,
        api: &OPENAI_COMPLETIONS,
        model: "spike-model",
        path: "/v1/chat/completions",
        images: true,
        custom: true,
    },
];

/// The custom provider's env name: `PIDROID_PROVIDER_` + the hex of its name `spike` (plan Decision 7).
const CUSTOM_ENV: &str = "PIDROID_PROVIDER_7370696B65";

/// The provider whose key `test_config` stores (the keyed row, plan Decision 12): the agent boots on it, and its key is
/// removed for every other row once the agent has booted.
fn boot_provider() -> String {
    keyed_row().expect("a built-in ships").id
}

fn row(label: &str) -> &'static Row {
    ROWS.iter().find(|r| r.label == label).unwrap()
}

/// The steps of SSE answer `fixture`: one chunk per event, then the end; with `gate`, the stream holds after its first
/// event until the gate opens.
fn script(fixture: &str, gate: Option<Arc<tokio::sync::Notify>>) -> Vec<Step> {
    let mut steps = Vec::new();
    for (i, ev) in fixture.split_inclusive("\n\n").enumerate() {
        steps.push(Step::Chunk(ev.as_bytes().to_vec()));
        if i == 0 {
            if let Some(g) = &gate {
                steps.push(Step::Gate(g.clone()));
            }
        }
    }
    steps.push(Step::End);
    steps
}

fn ensure(ok: bool, what: impl FnOnce() -> String) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err(what())
    }
}

/// A small JPEG in the VFS inbox of `conversation`; its VFS path.
fn inbox_image(data_dir: &std::path::Path, conversation: &str) -> String {
    let mut jpeg = Vec::new();
    image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(64, 48, |x, y| {
        image::Rgb([x as u8 * 4, y as u8 * 5, 90])
    }))
    .write_to(
        &mut std::io::Cursor::new(&mut jpeg),
        image::ImageFormat::Jpeg,
    )
    .unwrap();
    let rel = format!("inbox/attachments/{conversation}/20261206-120000-spike/photo.jpg");
    let on_disk = data_dir.join("vfs").join(&rel);
    std::fs::create_dir_all(on_disk.parent().unwrap()).unwrap();
    std::fs::write(&on_disk, &jpeg).unwrap();
    format!("/{rel}")
}

/// A new conversation on `r`'s model (picked, as from the required picker), selected (so `debugAbort` reaches it).
async fn conversation(agent: &Agent, r: &Row) -> Result<String, String> {
    let pick = AgentChoice {
        provider: r.provider.into(),
        model_id: r.model.into(),
        thinking_level: "off".into(),
    };
    let conv = agent
        .create_conversation(Some(&pick))
        .await
        .map_err(|e| e.to_string())?;
    agent
        .select_conversation(&conv)
        .await
        .map_err(|e| e.to_string())?;
    Ok(conv)
}

/// Whether the transcript of `conv` has `text` in an assistant line.
async fn answered(agent: &Agent, conv: &str, text: &str) -> Result<bool, String> {
    let lines = agent
        .transcript_of(Some(conv))
        .await
        .map_err(|e| e.to_string())?;
    Ok(lines
        .iter()
        .any(|(role, t)| role == "assistant" && t.contains(text)))
}

/// The key checks on every request the mock saw: the key only in the row's header with its prefix (keyless: no
/// `authorization` and no key anywhere), and never in the path or query.
fn check_requests(r: &Row, recs: &[Recorded]) -> Result<(), String> {
    ensure(!recs.is_empty(), || "the mock saw no request".into())?;
    for (i, rec) in recs.iter().enumerate() {
        let url = format!("{}?{}", rec.path, rec.query);
        ensure(!url.contains(KEY) && !rec.query.contains("key="), || {
            format!("request {i}: key in the URL {url}")
        })?;
        ensure(!String::from_utf8_lossy(&rec.body).contains(KEY), || {
            format!("request {i}: key in the body")
        })?;
        match r.auth {
            Auth::Keyed {
                header,
                prefix,
                others,
                ..
            } => {
                let slots: Vec<(&str, &str)> = [(header, prefix)]
                    .into_iter()
                    .chain(others.iter().copied())
                    .collect();
                let carrying: Vec<&(String, String)> = rec
                    .headers
                    .iter()
                    .filter(|(_, v)| v.contains(KEY))
                    .collect();
                ensure(carrying.len() == 1, || {
                    format!(
                        "request {i}: the key in {} headers: {:?}",
                        carrying.len(),
                        rec.headers
                    )
                })?;
                let (k, v) = carrying[0];
                ensure(
                    slots
                        .iter()
                        .any(|(h, p)| k == h && *v == format!("{p}{KEY}")),
                    || format!("request {i}: the key in `{k}: {v}`, not in a slot of {slots:?}"),
                )?;
                if k != header {
                    eprintln!(
                        "spike {}: the key in the row's slot `{k}`, not this API's `{header}`",
                        r.label
                    );
                }
            }
            Auth::Keyless => {
                for (k, v) in &rec.headers {
                    ensure(k != "authorization", || {
                        format!("request {i}: authorization header {v:?}")
                    })?;
                    ensure(!v.contains(KEY), || {
                        format!("request {i}: key in header {k}")
                    })?;
                }
            }
        }
    }
    Ok(())
}

/// The audit after the agent closed: no placeholder refusal, and egress only to `origin`.
fn check_audit(data_dir: &std::path::Path, origin: &str) -> Result<(), String> {
    let policy =
        PolicyStore::open(&data_dir.join("policy/policy.db")).map_err(|e| e.to_string())?;
    let rows = policy.audit_tail(100_000).map_err(|e| e.to_string())?;
    for a in &rows {
        ensure(
            a.kind != "PlaceholderRefused" && a.kind != "PlaceholderMisuse",
            || format!("audit {}: {}", a.kind, a.detail),
        )?;
        if a.kind == "Egress" {
            ensure(a.detail["origin"] == origin, || {
                format!("egress to another origin: {}", a.detail)
            })?;
        }
    }
    ensure(rows.iter().any(|a| a.kind == "Egress"), || {
        "no egress audited".into()
    })
}

/// Runs the four turns for `r` (`deep`), or only the streamed-text turn; `Err` says what failed first.
async fn run(r: &Row, deep: bool) -> Result<(), String> {
    let gate = Arc::new(tokio::sync::Notify::new());
    let api = r.api;
    let mut scripts = vec![script(api.text, None)]; // 1: text
    if deep {
        scripts.extend([
            script(api.tool, None),               // 2: the tool call
            script(api.text, None),               // 2: the answer after the tool result
            script(api.text, Some(gate.clone())), // 3: aborted mid-stream
        ]);
        if r.images {
            scripts.push(script(api.text, None)); // 4: image input
        }
    }
    let server = ScriptedServer::start(vec![(r.path, scripts)]).await;
    let mock = server.origin();
    let origin = r.origin.map_or_else(|| mock.clone(), str::to_string);

    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), &mock);
    cfg.debug_tools = true;
    cfg.origin_rewrites = r
        .origin
        .map(|o| vec![(o.to_string(), mock.clone())])
        .unwrap_or_default();
    let agent = within("start", Agent::start(cfg))
        .await
        .map_err(|e| format!("start: {e}"))?;

    let outcome = if deep {
        turns(&agent, r, &server, &origin, dir.path()).await
    } else {
        match setup(&agent, r, &origin).await {
            Ok(()) => text_turn(&agent, r).await,
            Err(e) => Err(e),
        }
    };
    gate.notify_one();
    within("close", agent.close())
        .await
        .map_err(|e| format!("close: {e}"))?;
    outcome?;
    check_requests(r, &server.requests())?;
    check_audit(dir.path(), &origin)
}

/// Binds the row's key (keyed rows): a built-in's as the app does (`provider-<id>`, the row's origin and header slots),
/// the custom provider's to its header and the mock's origin. Removes the boot provider's key for every other row,
/// grants `net:<origin>`, and registers the provider in the runtime.
async fn setup(agent: &Agent, r: &Row, origin: &str) -> Result<(), String> {
    let mut provider = json!({"id": r.provider});
    // The custom provider as Settings saves it (Rust's checks admit input only to a saved one).
    let spike = r.custom.then(|| CustomProvider {
        name: "spike".into(),
        base_url: format!("{origin}/v1"),
        local_network: true,
        key: matches!(r.auth, Auth::Keyed { .. }),
        models: vec![CustomModel {
            id: r.model.into(),
            name: None,
            context_window: None,
            input: Some(vec!["text".into(), "image".into()]),
        }],
    });
    if let Auth::Keyed { env, .. } = r.auth {
        let binding = if let Some(spike) = &spike {
            spike.binding()
        } else {
            builtin(r.provider)
                .and_then(builtin_binding)
                .ok_or_else(|| format!("{} is not a keyed built-in", r.provider))?
        };
        provider["placeholder"] = binding.placeholder().into();
        agent
            .secrets()
            .set(binding, KEY)
            .map_err(|e| format!("binding: {e}"))?;
        provider["env"] = env.into();
    }
    if let Some(spike) = spike {
        agent
            .apply_providers(&Registry::new(vec![spike], Vec::new()))
            .map_err(|e| format!("saving the custom provider: {e}"))?;
    }
    let boot = boot_provider();
    if r.provider != boot {
        agent
            .secrets()
            .remove(&secret_name(&boot))
            .map_err(|e| format!("removing the boot key: {e}"))?;
    }
    if r.custom {
        let mut custom = json!({
            "id": r.provider,
            "name": "spike",
            "baseUrl": format!("{origin}/v1"),
            "models": [{"id": r.model, "input": ["text", "image"]}],
        });
        if let Auth::Keyed { env, .. } = r.auth {
            custom["env"] = env.into();
        }
        provider["custom"] = custom;
    }
    agent
        .grants()
        .set(GrantSpec {
            capability: Capability::Net {
                origin: origin.to_string(),
            },
            target: Target::Any,
            mode: Mode::Allow,
            scope: GrantScope::Always,
        })
        .map_err(|e| format!("grant: {e}"))?;
    agent
        .debug_call(
            "agent",
            "debugUseProviders",
            &json!([[provider]]).to_string(),
        )
        .await
        .map_err(|e| format!("debugUseProviders: {e}"))?;
    Ok(())
}

/// Turn 1: streamed text; the transcript has the answer.
async fn text_turn(agent: &Agent, r: &Row) -> Result<(), String> {
    let conv = conversation(agent, r).await?;
    within("text", agent.submit("say it", "t1", Some(&conv)))
        .await
        .map_err(|e| format!("text turn: {e}"))?;
    ensure(answered(agent, &conv, ANSWER).await?, || {
        "text turn: no answer in the transcript".into()
    })
}

/// The four turns (the image turn only when the model takes images), after [`setup`].
async fn turns(
    agent: &Agent,
    r: &Row,
    server: &ScriptedServer,
    origin: &str,
    data_dir: &std::path::Path,
) -> Result<(), String> {
    setup(agent, r, origin).await?;
    text_turn(agent, r).await?;

    // 2: a tool call, its result, and the answer from a second request that carries it.
    let conv = conversation(agent, r).await?;
    let before = server.requests().len();
    within("tool", agent.submit("count", "t2", Some(&conv)))
        .await
        .map_err(|e| format!("tool turn: {e}"))?;
    let results = tool_results(agent).await;
    ensure(!results.is_empty(), || "tool turn: no tool result".into())?;
    let recs = server.requests();
    ensure(recs.len() == before + 2, || {
        format!("tool turn: {} requests", recs.len() - before)
    })?;
    ensure(
        String::from_utf8_lossy(&recs[before + 1].body).contains(r.api.tool_result_marker),
        || {
            format!(
                "tool turn: the second request has no {}",
                r.api.tool_result_marker
            )
        },
    )?;
    ensure(answered(agent, &conv, ANSWER).await?, || {
        "tool turn: no answer after the tool".into()
    })?;

    // 3: abort mid-stream (the stream holds after its first event).
    let conv = conversation(agent, r).await?;
    let before = server.requests().len();
    let submit = agent.submit("hold", "t3", Some(&conv));
    let abort = async {
        while server.requests().len() == before {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        agent.debug_call("agent", "debugAbort", "[]").await
    };
    let (submitted, aborted) = within("abort", async { tokio::join!(submit, abort) }).await;
    aborted.map_err(|e| format!("debugAbort: {e}"))?;
    if let Err(e) = &submitted {
        ensure(e.to_string().contains("abort"), || {
            format!("abort turn: {e}")
        })?;
    }
    ensure(!answered(agent, &conv, ANSWER).await?, || {
        "abort turn: the answer finished".into()
    })?;

    // 4: image input.
    if r.images {
        let conv = conversation(agent, r).await?;
        let before = server.requests().len();
        let path = inbox_image(data_dir, &conv);
        within(
            "image",
            agent.submit_with("what is this", "t4", Some(&conv), &[path]),
        )
        .await
        .map_err(|e| format!("image turn: {e}"))?;
        let recs = server.requests();
        let body = String::from_utf8_lossy(&recs[before].body).into_owned();
        // A JPEG's base64 starts `/9j/`.
        ensure(body.contains("/9j/"), || {
            "image turn: no image part in the request".into()
        })?;
        ensure(answered(agent, &conv, ANSWER).await?, || {
            "image turn: no answer".into()
        })?;
    }
    Ok(())
}

/// Every row, one after another; the results table is printed, and the test fails if any row fails.
#[tokio::test(flavor = "multi_thread")]
async fn spike_providers() {
    let mut failed = Vec::new();
    for r in ROWS {
        let res = run(r, true).await;
        eprintln!(
            "spike {:<32} {:<22} {}",
            r.label,
            r.api.name,
            res.as_ref()
                .map_or_else(|e| format!("FAIL: {e}"), |()| "pass".into())
        );
        if let Err(e) = res {
            failed.push(format!("{}: {e}", r.label));
        }
    }
    assert!(failed.is_empty(), "failed rows:\n{}", failed.join("\n"));
}

/// C1: OpenRouter sends `x-api-key` for its `anthropic-messages` models and `authorization: Bearer` for its
/// `openai-completions` models on one origin; each request carries only its own header.
#[tokio::test(flavor = "multi_thread")]
async fn spike_openrouter_two_headers() {
    for (label, other) in [
        ("openrouter/anthropic-messages", "authorization"),
        ("openrouter/openai-completions", "x-api-key"),
    ] {
        let r = row(label);
        let origin = r.origin.unwrap();
        let server = ScriptedServer::start(vec![(r.path, vec![script(r.api.text, None)])]).await;
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = test_config(dir.path(), &server.origin());
        cfg.debug_tools = true;
        cfg.origin_rewrites = vec![(origin.to_string(), server.origin())];
        let agent = within("start", Agent::start(cfg)).await.unwrap();
        let res = match setup(&agent, r, origin).await {
            Ok(()) => text_turn(&agent, r).await,
            Err(e) => Err(e),
        };
        within("close", agent.close()).await.unwrap();
        res.unwrap_or_else(|e| panic!("{label}: {e}"));
        let recs = server.requests();
        check_requests(r, &recs).unwrap_or_else(|e| panic!("{label}: {e}"));
        for rec in &recs {
            assert!(
                !rec.headers.iter().any(|(k, _)| k == other),
                "{label}: carries {other}: {:?}",
                rec.headers
            );
        }
        check_audit(dir.path(), origin).unwrap_or_else(|e| panic!("{label}: {e}"));
    }
}

/// Desktop cold boot at Task 1's start commit (376f535, `dist/agent.mjs` 4,360,224 bytes), release build: the median
/// of four runs' medians, measured interleaved with the spike builds (rulings file, "Task 1 spike"). Desktop boot
/// varies with machine load (the same build measured 640–1370 ms in one session), so compare on a quiet machine.
const BASELINE_BOOT_MS: f64 = 674.0;

/// A measurement, not a gate (C23, plan Decision 23): the median `Agent::start` time of 5 cold boots, each from a fresh
/// data directory, printed with its ratio to [`BASELINE_BOOT_MS`]. Run in release:
/// `cargo nextest run --release -p pidroid-core --features test-hooks --test provider_spike --run-ignored only
/// -E 'test(spike_cold_boot_ms)' --no-capture`.
#[tokio::test]
#[ignore = "measurement; run in release with --run-ignored only --no-capture"]
async fn spike_cold_boot_ms() {
    let mut times = Vec::new();
    for _ in 0..5 {
        let dir = tempfile::tempdir().unwrap();
        let cfg = test_config(dir.path(), "http://127.0.0.1:9");
        let t0 = std::time::Instant::now();
        let agent = within("start", Agent::start(cfg)).await.unwrap();
        times.push(t0.elapsed().as_secs_f64() * 1000.0);
        within("close", agent.close()).await.unwrap();
    }
    times.sort_by(f64::total_cmp);
    let median = times[2];
    eprintln!(
        "spike_cold_boot_ms: median {median:.1} ms of {times:.1?}; baseline {BASELINE_BOOT_MS} ms, ratio {:.3}",
        median / BASELINE_BOOT_MS
    );
}

/// C23: every API a shipped row uses has its mock fixtures (`tests/fixtures/providers/<api>/{text,tool}.sse`) and a
/// wire shape here.
#[test]
fn every_shipped_api_spiked() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/providers");
    for row in builtin_rows() {
        for api in &row.apis {
            for f in ["text.sse", "tool.sse"] {
                assert!(dir.join(api).join(f).is_file(), "{}: no {api}/{f}", row.id);
            }
            assert!(
                api_named(api).is_some(),
                "{}: no wire shape for {api}",
                row.id
            );
        }
    }
}

/// A `'static` copy of `s` (a spike row built from the fixtures lives for the test run).
fn leak(s: impl Into<String>) -> &'static str {
    Box::leak(s.into().into_boxed_str())
}

/// C23: one streamed-text turn per row and API of the generated table, on the model `builtin-models.json` lists for
/// it, against the row's mock: the key only in that API's header slot (the row's binding), nowhere else, and egress to
/// no other origin. Rows are data: nothing here names a provider (C21).
#[tokio::test(flavor = "multi_thread")]
async fn spike_each_row() {
    let mut failed = Vec::new();
    let mut ran = 0;
    for row in builtin_rows() {
        let models = row_models(&row.id);
        assert_eq!(
            models.len(),
            row.apis.len(),
            "{}: one model per API",
            row.id
        );
        for m in models {
            let api = api_named(&m.api)
                .unwrap_or_else(|| panic!("{}: no wire shape for {}", row.id, m.api));
            let slot = ApiPreset::from_api(&m.api)
                .unwrap_or_else(|| panic!("{}: no preset for {}", row.id, m.api))
                .slot();
            let base = url::Url::parse(&m.base_url).unwrap();
            let others: Vec<_> = builtin(&row.id)
                .and_then(builtin_binding)
                .unwrap_or_else(|| panic!("{} is not a keyed built-in", row.id))
                .auths
                .into_iter()
                .filter(|s| *s != slot)
                .collect();
            let r = Row {
                label: leak(format!("{}/{}", row.id, m.api)),
                provider: leak(row.id.clone()),
                origin: Some(leak(row.origin.clone())),
                auth: Auth::Keyed {
                    env: leak(row.env.clone()),
                    header: leak(slot.header.clone()),
                    prefix: leak(slot.prefix.clone()),
                    others: Box::leak(
                        others
                            .iter()
                            .map(|s| (leak(s.header.clone()), leak(s.prefix.clone())))
                            .collect::<Vec<_>>()
                            .into_boxed_slice(),
                    ),
                },
                api,
                model: leak(m.id.clone()),
                path: leak(format!(
                    "{}{}",
                    base.path().trim_end_matches('/'),
                    api.suffix.replace("{model}", &m.id)
                )),
                images: m.images,
                custom: false,
            };
            let res = run(&r, false).await;
            ran += 1;
            eprintln!(
                "spike {:<44} {:<40} {}",
                r.label,
                r.model,
                res.as_ref()
                    .map_or_else(|e| format!("FAIL: {e}"), |()| "pass".into())
            );
            if let Err(e) = res {
                failed.push(format!("{}: {e}", r.label));
            }
        }
    }
    eprintln!("spike_each_row: {ran} runs");
    assert!(failed.is_empty(), "failed rows:\n{}", failed.join("\n"));
}
