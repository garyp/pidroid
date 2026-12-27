//! Extension providers at agent start: egress's routes, the broker's `model:` list and the secrets
//! egress applies come from the same registry the runtime's provider list does.

use crate::common;

use std::time::Duration;

use common::{config_without_default, inline, install, within, TEST_KEY};
use pidroid_core::agent::{Agent, AgentError};
use pidroid_core::egress::{AuthSlot, SecretBinding};
use serde_json::json;
use test_support::ScriptedServer;

const ORIGIN: &str = "https://ext.test";

/// Source exporting one pi-ai `Provider` per id, built as an installed extension builds one: pi-ai's
/// `createProvider` with the OpenAI chat-completions API and one fixed model `m1`. `ext-free` is the keyless
/// pattern (an api-key auth that resolves a fixed non-secret key without an `Authorization` header, and models that
/// tag their requests as the provider); every other id asks for a stored key with `envApiKeyAuth`.
fn provider_source(ids: &[&str]) -> String {
    let mut src = String::from(
        "import { envApiKeyAuth } from \"@earendil-works/pi-ai\";\n\
         import { createProvider } from \"@earendil-works/pi-ai/models\";\n\
         import { openAICompletionsApi } from \"@earendil-works/pi-ai/api/openai-completions.lazy\";\n",
    );
    for (i, id) in ids.iter().enumerate() {
        let (auth, headers) = if *id == "ext-free" {
            (
                "{ apiKey: { name: \"Free\", resolve: async () => ({ auth: { apiKey: \"keyless\", headers: { Authorization: null } } }) } }".to_string(),
                format!(" headers: {{ \"x-pidroid-provider\": \"{id}\" }},"),
            )
        } else {
            (
                format!("{{ apiKey: envApiKeyAuth(\"{id}\", [\"UNUSED_KEY\"]) }}"),
                String::new(),
            )
        };
        src.push_str(&format!(
            "export const p{i} = createProvider({{ id: \"{id}\", name: \"{id}\", baseUrl: \"https://ext.test/v1\", auth: {auth}, \
             models: [{{ id: \"m1\", name: \"M1\", api: \"openai-completions\", provider: \"{id}\", baseUrl: \"https://ext.test/v1\", \
             reasoning: false, input: [\"text\"], cost: {{ input: 0, output: 0, cacheRead: 0, cacheWrite: 0 }}, \
             contextWindow: 4096, maxTokens: 1024,{headers} }}], api: openAICompletionsApi() }});\n"
        ));
    }
    src
}

/// Extension `demo` declaring the keyless provider `ext-free` and the keyed `ext-keyed` (key to
/// `ORIGIN` only).
fn demo() -> pidroid_core::ext::Snapshot {
    let mut snap = inline(
        "demo",
        &format!("import {{ defineExtension }} from \"@earendil-works/pi-durable\";\n{}export const E = defineExtension({{ name: \"demo\", tools: [] }});\n", provider_source(&["ext-free", "ext-keyed"])),
    );
    let pkg = json!({
        "name": "demo",
        "version": "1.0.0",
        "pidroid": {
            "extensions": ["./index.ts"],
            "test": "./test.ts",
            "providers": {
                "ext-free": {"name": "Free", "origins": [{"origin": ORIGIN}]},
                "ext-keyed": {
                    "name": "Keyed",
                    "key": {"origins": [ORIGIN], "header": "authorization", "prefix": "Bearer "},
                    "origins": [{"origin": ORIGIN}],
                },
            },
        },
    });
    snap.files
        .insert("package.json".into(), serde_json::to_vec(&pkg).unwrap());
    snap
}

fn binding(name: &str, origin: &str) -> SecretBinding {
    SecretBinding {
        name: name.into(),
        origins: vec![origin.into()],
        auths: vec![AuthSlot {
            user: None,
            header: "authorization".into(),
            prefix: "Bearer ".into(),
        }],
        method: "api_key".into(),
    }
}

async fn start(dir: &std::path::Path, server: &ScriptedServer) -> Agent {
    let cfg = config_without_default(dir, &server.origin());
    within("start", async {
        loop {
            match Agent::start(cfg.clone()).await {
                Err(AgentError::DataDirLocked) => {
                    tokio::time::sleep(Duration::from_millis(20)).await
                }
                res => return res.unwrap(),
            }
        }
    })
    .await
}

/// An active installed extension's providers are routed as soon as the agent has started.
#[tokio::test]
async fn ext_provider_routed_after_start() {
    let server = ScriptedServer::start(vec![]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[demo()]);
    let agent = start_debug(dir.path(), &server).await;
    let routed: Vec<String> = agent
        .debug_model_routes()
        .into_iter()
        .map(|r| r.provider)
        .collect();
    assert!(routed.contains(&"ext-free".to_string()), "{routed:?}");
    assert!(routed.contains(&"ext-keyed".to_string()), "{routed:?}");
    let listed = agent.debug_model_providers();
    assert!(listed.contains(&"ext-free".to_string()), "{listed:?}");
    // The providers the extension built with `createProvider` are in the runtime's model list, keyless or not.
    let models = runtime_models(&agent).await;
    assert!(models.contains(&"ext-free/m1".to_string()), "{models:?}");
    assert!(models.contains(&"ext-keyed/m1".to_string()), "{models:?}");
    agent.close().await.unwrap();
}

/// A key stored under another binding than the declared one never reaches egress, at start or
/// after a change; the declared binding does.
#[tokio::test]
async fn uncounted_ext_key_not_applied() {
    let server = ScriptedServer::start(vec![]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[demo()]);
    let agent = start(dir.path(), &server).await;
    let secrets = agent.secrets();
    secrets
        .set(
            binding("provider-ext-keyed", "https://other.test"),
            TEST_KEY,
        )
        .unwrap();
    assert!(!agent
        .debug_egress_binding_names()
        .contains(&"provider-ext-keyed".to_string()));
    secrets
        .set(binding("provider-ext-keyed", ORIGIN), TEST_KEY)
        .unwrap();
    assert!(agent
        .debug_egress_binding_names()
        .contains(&"provider-ext-keyed".to_string()));
    agent.close().await.unwrap();
}

/// What the runtime was last told its providers are (`debugBootConfig`, which `setProviders`
/// updates), as one JSON text.
async fn runtime_providers(agent: &Agent) -> String {
    let boot = agent
        .debug_call("agent", "debugBootConfig", "[]")
        .await
        .unwrap();
    let boot: serde_json::Value = serde_json::from_str(&boot).unwrap();
    boot["providers"].as_str().unwrap().to_owned()
}

/// The origins of the routes of the `demo` extension's providers.
fn ext_routes(agent: &Agent) -> Vec<String> {
    agent
        .debug_model_routes()
        .into_iter()
        .filter(|r| ["ext-free", "ext-keyed"].contains(&r.provider.as_str()))
        .map(|r| r.origin)
        .collect()
}

/// The `provider/model` ids of the runtime's chat model list.
async fn runtime_models(agent: &Agent) -> Vec<String> {
    let list = agent.debug_call("agent", "models", "[]").await.unwrap();
    let list: serde_json::Value = serde_json::from_str(&list).unwrap();
    list.as_array()
        .unwrap()
        .iter()
        .map(|m| {
            format!(
                "{}/{}",
                m["provider"].as_str().unwrap(),
                m["id"].as_str().unwrap()
            )
        })
        .collect()
}

async fn start_debug(dir: &std::path::Path, server: &ScriptedServer) -> Agent {
    let mut cfg = config_without_default(dir, &server.origin());
    cfg.debug_tools = true;
    within("start", Agent::start(cfg)).await.unwrap()
}

fn egress_has_key(agent: &Agent) -> bool {
    agent
        .debug_egress_binding_names()
        .contains(&"provider-ext-keyed".to_string())
}

/// Turning an extension off and on again re-applies its providers: routes, the broker's `model:`
/// list, egress's key and the runtime's list all follow, with no restart.
#[tokio::test(flavor = "multi_thread")]
async fn activate_applies_providers() {
    let server = ScriptedServer::start(vec![]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[demo()]);
    let agent = start_debug(dir.path(), &server).await;
    agent
        .secrets()
        .set(binding("provider-ext-keyed", ORIGIN), TEST_KEY)
        .unwrap();
    assert!(egress_has_key(&agent));
    assert!(runtime_providers(&agent).await.contains("ext-free"));

    within("deactivate", agent.deactivate("demo"))
        .await
        .unwrap();
    let seen = runtime_providers(&agent).await;
    assert!(
        !seen.contains("ext-free") && !seen.contains("ext-keyed"),
        "{seen}"
    );
    assert!(ext_routes(&agent).is_empty());
    assert!(!agent
        .debug_model_providers()
        .contains(&"ext-free".to_string()));
    // The stored key stays, but egress no longer holds it.
    assert!(!egress_has_key(&agent));

    within("activate", agent.activate("demo", "1.0.0"))
        .await
        .unwrap();
    let seen = runtime_providers(&agent).await;
    assert!(seen.contains("ext-free"), "{seen}");
    assert!(seen.contains("pidroid-secret:provider-ext-keyed"), "{seen}");
    assert!(egress_has_key(&agent));
    assert!(agent
        .debug_model_providers()
        .contains(&"ext-free".to_string()));
    agent.close().await.unwrap();
}

/// An active extension replaced by a version that moves its key to another origin: egress no
/// longer injects the old key, and the runtime's list has no placeholder for it.
#[tokio::test(flavor = "multi_thread")]
async fn update_with_changed_key_origins_reapplies() {
    let server = ScriptedServer::start(vec![]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[demo()]);
    let agent = start_debug(dir.path(), &server).await;
    agent
        .secrets()
        .set(binding("provider-ext-keyed", ORIGIN), TEST_KEY)
        .unwrap();
    assert!(egress_has_key(&agent));
    // The runtime learns of a saved key with the next apply (here, turning demo on again).
    within("activate", agent.activate("demo", "1.0.0"))
        .await
        .unwrap();
    assert!(runtime_providers(&agent)
        .await
        .contains("pidroid-secret:provider-ext-keyed"));

    let moved = "https://moved.test";
    let mut snap = demo();
    let mut pkg: serde_json::Value = serde_json::from_slice(&snap.files["package.json"]).unwrap();
    pkg["version"] = "2.0.0".into();
    pkg["pidroid"]["providers"]["ext-keyed"]["key"]["origins"] = json!([moved]);
    pkg["pidroid"]["providers"]["ext-keyed"]["origins"] = json!([{"origin": moved}]);
    snap.files
        .insert("package.json".into(), serde_json::to_vec(&pkg).unwrap());
    let store = agent.extensions();
    let id = store
        .stage(&snap, "{}", &pidroid_core::ext::api_stamp())
        .unwrap();
    store.install(&id).unwrap();
    within("activate", agent.activate("demo", "2.0.0"))
        .await
        .unwrap();

    assert!(!egress_has_key(&agent), "the old key is still loaded");
    let seen = runtime_providers(&agent).await;
    assert!(seen.contains("ext-keyed"), "{seen}");
    assert!(
        !seen.contains("pidroid-secret:provider-ext-keyed"),
        "{seen}"
    );
    let routed: Vec<_> = agent
        .debug_model_routes()
        .into_iter()
        .filter(|r| r.provider == "ext-keyed")
        .map(|r| r.origin)
        .collect();
    assert_eq!(
        routed,
        [moved],
        "ext-keyed is routed to its new origin only"
    );
    agent.close().await.unwrap();
}

/// Turning on a version that declares a provider another extension already has is refused,
/// naming the owner, and nothing about the other extension changes.
#[tokio::test(flavor = "multi_thread")]
async fn activate_refuses_a_clashing_provider() {
    let server = ScriptedServer::start(vec![]).await;
    let dir = tempfile::tempdir().unwrap();
    let other = inline(
        "other",
        &format!("import {{ defineExtension }} from \"@earendil-works/pi-durable\";\n{}export const E = defineExtension({{ name: \"other\", tools: [] }});\n", provider_source(&["ext-free"])),
    );
    install(dir.path(), &[demo(), other]);
    // The store's own checks keep two extensions from declaring one id, so the clash is written
    // into the row, as a restored archive or a changed build could leave it.
    let mut pkg: serde_json::Value =
        serde_json::from_slice(&inline("other", "").files["package.json"]).unwrap();
    pkg["pidroid"]["providers"] =
        json!({"ext-free": {"name": "Dup", "origins": [{"origin": ORIGIN}]}});
    let db = rusqlite::Connection::open(dir.path().join("policy/policy.db")).unwrap();
    db.execute(
        "UPDATE extensions SET manifest_json = ?1, active = 0 WHERE name = 'other'",
        [pkg.to_string()],
    )
    .unwrap();
    drop(db);
    let agent = start_debug(dir.path(), &server).await;
    let err = within("activate", agent.activate("other", "1.0.0"))
        .await
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("pidroid.providers.ext-free: extension demo already declares this provider"),
        "{err}"
    );
    assert!(runtime_providers(&agent).await.contains("ext-free"));
    agent.close().await.unwrap();
}

/// A keyed extension provider on a plain-http origin of the local network, keyed after the agent
/// started: once the key is stored and applied, the agent's model list (Rust's usable filter)
/// holds its model.
#[tokio::test(flavor = "multi_thread")]
async fn local_keyed_ext_provider_lists_models_once_keyed() {
    let server = ScriptedServer::start(vec![]).await;
    let dir = tempfile::tempdir().unwrap();
    let lan = "http://llm.test";
    let mut snap = inline(
        "lan",
        &format!("import {{ defineExtension }} from \"@earendil-works/pi-durable\";\n{}export const E = defineExtension({{ name: \"lan\", tools: [] }});\n", provider_source(&["ext-lan"])),
    );
    let pkg = json!({
        "name": "lan",
        "version": "1.0.0",
        "pidroid": {
            "extensions": ["./index.ts"],
            "test": "./test.ts",
            "providers": {
                "ext-lan": {
                    "name": "Lan",
                    "key": {"origins": [lan], "header": "authorization", "prefix": "Bearer "},
                    "origins": [{"origin": lan, "localNetwork": true}],
                },
            },
        },
    });
    snap.files
        .insert("package.json".into(), serde_json::to_vec(&pkg).unwrap());
    install(dir.path(), &[snap]);
    let agent = start_debug(dir.path(), &server).await;
    assert!(runtime_models(&agent)
        .await
        .contains(&"ext-lan/m1".to_string()));
    let ids = |m: Vec<pidroid_core::models::ModelInfo>| {
        m.into_iter()
            .map(|m| format!("{}/{}", m.provider, m.id))
            .collect::<Vec<_>>()
    };
    assert!(!ids(agent.models().await.unwrap()).contains(&"ext-lan/m1".to_string()));
    agent
        .secrets()
        .set_on_local_network(binding("provider-ext-lan", lan), TEST_KEY)
        .unwrap();
    agent
        .apply_providers(&agent.registry().unwrap())
        .await
        .unwrap();
    let listed = ids(agent.models().await.unwrap());
    assert!(listed.contains(&"ext-lan/m1".to_string()), "{listed:?}");
    agent.close().await.unwrap();
}

/// An extension left off because a built-in has its name declares nothing any more: its
/// replacement under another name can declare the same provider and serves it.
#[tokio::test(flavor = "multi_thread")]
async fn a_left_off_extension_leaves_its_provider_to_its_replacement() {
    let server = ScriptedServer::start(vec![]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[demo()]);
    let files = dir.path().join("vfs/extensions");
    std::fs::rename(files.join("demo"), files.join("git")).unwrap();
    rusqlite::Connection::open(dir.path().join("policy/policy.db"))
        .unwrap()
        .execute(
            "UPDATE extensions SET name = 'git', \
             manifest_json = replace(manifest_json, '\"name\":\"demo\"', '\"name\":\"git\"')",
            [],
        )
        .unwrap();
    let mut replacement = demo();
    for path in ["package.json", "index.ts"] {
        let text = String::from_utf8(replacement.files[path].clone())
            .unwrap()
            .replace("name\":\"demo\"", "name\":\"mine\"")
            .replace("name: \"demo\"", "name: \"mine\"");
        replacement.files.insert(path.into(), text.into_bytes());
    }
    install(dir.path(), &[replacement]);
    let agent = start_debug(dir.path(), &server).await;
    assert!(runtime_providers(&agent).await.contains("ext-free"));
    within("activate", agent.activate("mine", "1.0.0"))
        .await
        .unwrap();
    agent.close().await.unwrap();
}
