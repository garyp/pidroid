//! Extension providers at agent start: egress's routes, the broker's `model:` list and the secrets
//! egress applies come from the same registry the runtime's provider list does.

mod common;

use std::time::Duration;

use common::{config_without_default, inline, install, within, TEST_KEY};
use pidroid_core::agent::{Agent, AgentError};
use pidroid_core::egress::{AuthSlot, SecretBinding};
use serde_json::json;
use test_support::ScriptedServer;

const ORIGIN: &str = "https://ext.test";

/// Extension `demo` declaring the keyless provider `ext-free` and the keyed `ext-keyed` (key to
/// `ORIGIN` only).
fn demo() -> pidroid_core::ext::Snapshot {
    let mut snap = inline(
        "demo",
        "import { defineExtension } from \"@earendil-works/pi-durable\";\nexport default defineExtension({ name: \"demo\" });\n",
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
    let agent = start(dir.path(), &server).await;
    let routed: Vec<String> = agent
        .debug_model_routes()
        .into_iter()
        .map(|r| r.provider)
        .collect();
    assert!(routed.contains(&"ext-free".to_string()), "{routed:?}");
    assert!(routed.contains(&"ext-keyed".to_string()), "{routed:?}");
    let listed = agent.debug_model_providers();
    assert!(listed.contains(&"ext-free".to_string()), "{listed:?}");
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
