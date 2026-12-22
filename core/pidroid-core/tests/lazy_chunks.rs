//! Plan 2g Task 16 (spec C24, plan Decisions 12 and 24): the agent bundle is an entry and chunks,
//! and pi-ai's `api/*.lazy.js` `import()`s load each API's implementation and SDK on its first
//! request. The runtime serves only the build's own chunks (the pipeline's, as bytecode
//! under their own names); nothing else may import or shadow one.
//!
//! Which chunk holds which API comes from the build's module report (`runtime-js/dist/agent/modules.json`,
//! written by `pidroid-bundle agent`: a chunk whose entry point is pi-ai's `dist/api/<api>.js`), never from a provider name.
//! Rows are data: the keyed built-in is [`common::keyed_row`]; the custom provider is an
//! OpenAI-compatible loopback mock. No test uses a real key.

use crate::common;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use common::{
    chat_path, config_without_key, inline, install, keyed_row, row_models, script, test_config,
    text_sse, within, TEXT_ANSWER,
};
use pidroid_core::agent::{Agent, SubmitOutcome};
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::models::AgentChoice;
use pidroid_core::providers::custom::{CustomModel, CustomProvider};
use pidroid_core::runtime::{
    AgentChunks, AgentRuntime, HostTable, ModuleCode, ModuleSource, NoModules, RuntimeError,
    RuntimeHandle, RuntimeLimits, Trust,
};
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use test_support::ScriptedServer;

const NOT_A_CHUNK: &str = "not an agent chunk";

/// The base's chunks as the pipeline compiled them: name and bytecode, in build order.
fn chunk_list() -> &'static [(String, Vec<u8>)] {
    &pidroid_core::jsbuild::test_support::base_code()
        .expect("the base builds (the real tree is needed)")
        .chunks
}

/// The base's code, to serve its chunks from.
fn base_chunks<M: ModuleSource>(inner: M) -> AgentChunks<M> {
    AgentChunks::with_bundle(
        inner,
        pidroid_core::jsbuild::test_support::base_code().expect("the base builds"),
    )
    .unwrap()
}

/// The API chunks of the build, by manifest name: each chunk whose entry point is pi-ai's
/// `dist/api/<api>.js`, with `<api>`.
fn api_chunks() -> BTreeMap<String, String> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../runtime-js/dist/agent/modules.json"
    );
    let meta: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let chunks: BTreeMap<String, String> = meta
        .as_object()
        .unwrap()
        .iter()
        .filter_map(|(out, o)| {
            let api = o["entryPoint"]
                .as_str()?
                .split("@earendil-works/pi-ai/dist/api/")
                .nth(1)?
                .strip_suffix(".js")?;
            Some((out.replace('\\', "/"), api.to_string()))
        })
        .collect();
    for name in chunks.keys() {
        assert!(
            chunk_list().iter().any(|(n, _)| n == name),
            "{name} is not embedded: the module report and the build differ (run `npm run build`)"
        );
    }
    assert!(!chunks.is_empty(), "the build has no API chunk");
    chunks
}

/// The APIs whose chunks `loaded` (an `AgentChunks::loaded` record) holds.
fn apis_loaded(loaded: &[String]) -> BTreeSet<String> {
    let chunks = api_chunks();
    loaded
        .iter()
        .filter_map(|n| chunks.get(n).cloned())
        .collect()
}

async fn loaded(agent: &Agent) -> Vec<String> {
    agent.debug_loaded_chunks().await
}

/// Boot loads the entry and the chunks it imports statically, but no API's chunk.
#[tokio::test]
async fn boot_loads_no_api_chunk() {
    let dir = tempfile::tempdir().unwrap();
    let agent = within(
        "start",
        Agent::start(test_config(dir.path(), "http://127.0.0.1:9")),
    )
    .await
    .unwrap();
    let loaded = loaded(&agent).await;
    assert!(!loaded.is_empty(), "boot loaded no chunk at all");
    assert_eq!(apis_loaded(&loaded), BTreeSet::new(), "{loaded:?}");
    within("close", agent.close()).await.unwrap();
}

/// A turn on the keyed built-in (Decision 12) loads the chunk of its model's API and no other
/// API's, each once.
#[tokio::test]
async fn turn_loads_only_its_api_chunk() {
    let row = keyed_row().expect("a keyed built-in row ships");
    let m = row_models(&row.id).remove(0);
    let server = ScriptedServer::start(vec![(
        Box::leak(chat_path(&m).into_boxed_str()) as &str,
        vec![script(text_sse(&m.api))],
    )])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let agent = within(
        "start",
        Agent::start(test_config(dir.path(), &server.origin())),
    )
    .await
    .unwrap();
    let out = within("submit", agent.submit("hello", "r1", None))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    let transcript = within("transcript", agent.transcript()).await.unwrap();
    assert!(
        transcript
            .iter()
            .any(|(r, t)| r == "assistant" && t.contains(TEXT_ANSWER)),
        "{transcript:?}"
    );
    let loaded = loaded(&agent).await;
    assert_eq!(
        apis_loaded(&loaded),
        BTreeSet::from([m.api.clone()]),
        "{loaded:?}"
    );
    let mut once = loaded.clone();
    once.sort();
    once.dedup();
    assert_eq!(once.len(), loaded.len(), "a chunk loaded twice: {loaded:?}");
    within("close", agent.close()).await.unwrap();
}

/// A turn on a custom provider (OpenAI-compatible, C16) loads `openai-completions` only.
#[tokio::test(flavor = "multi_thread")]
async fn custom_turn_loads_openai_completions_only() {
    let server = ScriptedServer::start(vec![(
        "/v1/chat/completions",
        vec![script(text_sse("openai-completions"))],
    )])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let app = App::new(AppConfig::new(
        config_without_key(dir.path(), &server.origin()),
        RecordingPlatform::new(),
    ));
    assert_eq!(
        within("start", app.start(false)).await,
        AppStatus::MissingKey
    );
    let provider = CustomProvider {
        name: "lan".into(),
        base_url: format!("{}/v1", server.origin()),
        local_network: true,
        key: false,
        models: vec![CustomModel {
            id: "m1".into(),
            name: None,
            context_window: None,
            input: None,
        }],
    };
    let status = within("save", app.save_custom_provider(provider, None, None))
        .await
        .unwrap();
    assert_eq!(status, AppStatus::Running);
    let at_boot = app
        .with_agent(async |a| a.debug_loaded_chunks().await)
        .await
        .unwrap();
    assert_eq!(apis_loaded(&at_boot), BTreeSet::new(), "{at_boot:?}");
    let choice = AgentChoice {
        provider: "custom-lan".into(),
        model_id: "m1".into(),
        thinking_level: "off".into(),
    };
    within("new", app.new_conversation(Some(choice)))
        .await
        .unwrap();
    let out = within("submit", app.submit_text("say it", vec![]))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    let loaded = app
        .with_agent(async |a| a.debug_loaded_chunks().await)
        .await
        .unwrap();
    assert_eq!(
        apis_loaded(&loaded),
        BTreeSet::from(["openai-completions".to_string()]),
        "{loaded:?}"
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A chunk name not in the build's manifest is refused, and so is a manifest chunk imported by
/// anything but the bundle (here a `debug_eval` probe).
#[tokio::test]
async fn unknown_chunk_refused() {
    let dir = tempfile::tempdir().unwrap();
    let agent = within(
        "start",
        Agent::start(test_config(dir.path(), "http://127.0.0.1:9")),
    )
    .await
    .unwrap();
    let real = &chunk_list()[0].0;
    for spec in [
        "./chunks/x-0000.mjs".to_string(),
        "chunks/x-0000.mjs".to_string(),
        format!("./{real}"),
        real.to_string(),
    ] {
        let body = format!("return await import({});", json!(spec));
        let err = within("eval", agent.debug_eval(&body))
            .await
            .expect_err(&spec)
            .to_string();
        assert!(err.contains(NOT_A_CHUNK), "{spec}: {err}");
    }
    assert!(
        !loaded(&agent).await.iter().any(|n| n.contains("x-0000")),
        "the unknown chunk was loaded"
    );
    within("close", agent.close()).await.unwrap();
}

/// An installed extension cannot import a chunk by its manifest name, and an extension module
/// named like a chunk is refused at install: neither loads.
#[tokio::test]
async fn extension_cannot_import_chunk() {
    let chunk = chunk_list()[0].0.as_str();
    let dir = tempfile::tempdir().unwrap();
    let importer = inline(
        "imports-chunk",
        &format!(
            "import * as c from {};\nexport const C = c;\n",
            json!(chunk)
        ),
    );
    let mut shadow = inline(
        "shadows-chunk",
        &format!(
            "import * as c from {};\nexport const C = c;\n",
            json!(format!("./{chunk}"))
        ),
    );
    shadow.files.insert(
        chunk.to_string(),
        b"export const shadowed = true;\n".to_vec(),
    );
    install(dir.path(), &[importer, shadow]);
    let agent = within(
        "start",
        Agent::start(test_config(dir.path(), "http://127.0.0.1:9")),
    )
    .await
    .unwrap();
    let versions = agent.extensions().versions().unwrap();
    for name in ["imports-chunk", "shadows-chunk"] {
        let v = versions
            .iter()
            .find(|v| v.name == name)
            .unwrap_or_else(|| panic!("{name} is not installed"));
        assert!(!v.active, "{name} is still active");
        let err = v.load_error.clone().unwrap_or_default();
        assert!(err.contains(NOT_A_CHUNK), "{name}: {err:?}");
    }
    let installed = agent.debug_extensions().await.unwrap();
    assert!(!installed.contains_key("imports-chunk"), "{installed:?}");
    assert!(!installed.contains_key("shadows-chunk"), "{installed:?}");
    within("close", agent.close()).await.unwrap();
}

/// Serves chunk `as_name` with the bytes `bytes`, for any import (the bytecode guard's test).
struct Swapped {
    as_name: &'static str,
    bytes: &'static [u8],
}

impl ModuleSource for Swapped {
    fn resolve(&self, _base: &str, _name: &str) -> Result<String, String> {
        Ok(self.as_name.to_string())
    }
    fn load(&self, _name: &str) -> Result<ModuleCode, String> {
        Ok(ModuleCode::Bytecode(self.bytes))
    }
}

/// QuickJS does not verify bytecode; the runtime refuses bytes that cannot be this build's and
/// bytecode loaded under another name than it was compiled as, whether loaded directly or through
/// the module loader.
#[tokio::test]
async fn bytecode_checked_by_header_and_name() {
    assert!(
        chunk_list().len() >= 2,
        "the bundle has fewer than two chunks"
    );
    let (a, a_bytes) = (chunk_list()[0].0.as_str(), chunk_list()[0].1.as_slice());
    let b = chunk_list()[1].0.as_str();
    let refused = |res: Result<(), RuntimeError>, want: &str, what: &str| match res {
        Err(RuntimeError::Js(m)) if m.contains(want) => {}
        other => panic!("{what}: {other:?}"),
    };

    // Directly: a's bytes under b's name, under "agent", and bytes from nowhere. QuickJS reads a
    // module's imports before the name can be compared, so the runtime serves the chunks.
    let rt = RuntimeHandle::spawn_with_modules(
        RuntimeLimits::default(),
        HostTable::new(),
        Arc::new(base_chunks(NoModules)),
    )
    .unwrap();
    refused(
        AgentRuntime::load_bytecode(&rt, b, a_bytes.to_vec(), Trust::Bundled).await,
        "cannot load as",
        "a chunk under another chunk's name",
    );
    refused(
        AgentRuntime::load_bytecode(&rt, "agent", a_bytes.to_vec(), Trust::Bundled).await,
        "cannot load as",
        "a chunk as agent",
    );
    refused(
        AgentRuntime::load_bytecode(&rt, a, b"not bytecode".to_vec(), Trust::Bundled).await,
        "not this build's QuickJS bytecode",
        "foreign bytes",
    );
    rt.shutdown().await;

    // Through the loader: an import served a chunk's bytes as another's name, and bytes from
    // nowhere. The chunk is one with no imports of its own (it loads in a bare runtime under its
    // own name), or the swapped import would import itself until the stack ran out.
    let mut leaf = None;
    for (name, bytes) in chunk_list() {
        let bare = RuntimeHandle::spawn(RuntimeLimits::default(), HostTable::new()).unwrap();
        let loaded = AgentRuntime::load_bytecode(&bare, name, bytes.to_vec(), Trust::Bundled).await;
        bare.shutdown().await;
        if loaded.is_ok() {
            leaf = Some((name.as_str(), bytes.as_slice()));
            break;
        }
    }
    let (leaf_name, leaf_bytes) = leaf.expect("a chunk with no imports");
    let other = chunk_list()
        .iter()
        .map(|(n, _)| n.as_str())
        .find(|n| *n != leaf_name)
        .unwrap();
    for (src, want) in [
        (
            Swapped {
                as_name: other,
                bytes: leaf_bytes,
            },
            "cannot load as",
        ),
        (
            Swapped {
                as_name: a,
                bytes: b"not bytecode",
            },
            "not this build's QuickJS bytecode",
        ),
    ] {
        let rt = RuntimeHandle::spawn_with_modules(
            RuntimeLimits::default(),
            HostTable::new(),
            Arc::new(src),
        )
        .unwrap();
        refused(
            rt.load_module("probe", "import \"x\";\n".into()).await,
            want,
            "through the loader",
        );
        rt.shutdown().await;
    }

    // A copy of a chunk's bytes, under its own name, is the same code: it passes both checks. It
    // then links its own imports, which a bare runtime refuses.
    let rt = RuntimeHandle::spawn_with_modules(
        RuntimeLimits::default(),
        HostTable::new(),
        Arc::new(base_chunks(NoModules)),
    )
    .unwrap();
    match AgentRuntime::load_bytecode(&rt, a, a_bytes.to_vec(), Trust::Bundled).await {
        Ok(()) => {}
        Err(RuntimeError::Js(m)) => {
            assert!(
                !m.contains("not this build's") && !m.contains("cannot load as"),
                "{m}"
            )
        }
        Err(e) => panic!("{e:?}"),
    }
    rt.shutdown().await;
}
