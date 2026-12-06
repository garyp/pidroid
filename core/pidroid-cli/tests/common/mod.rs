//! Shared helpers for the CLI's integration tests.

use std::process::Command;

use pidroid_core::providers::BUILTINS;

/// The CLI binary with no built-in provider key inherited from the developer's environment.
///
/// `run` imports every built-in row's api-key env var, so a key set in the outer shell
/// (`OPENAI_API_KEY`, ...) would be sealed and sent to the real provider. Tests must never use a
/// real key: each built-in env name is removed, and a test sets only the `test-key` it needs.
pub fn pidroid_cli() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_pidroid-cli"));
    for env in builtin_key_envs() {
        cmd.env_remove(env);
    }
    cmd
}

/// Every built-in row's api-key env var name.
#[allow(dead_code)] // Not every test binary uses it.
pub fn builtin_key_envs() -> Vec<&'static str> {
    BUILTINS
        .iter()
        .filter_map(|b| b.api_key().map(|m| m.env))
        .collect()
}

/// Per shipped built-in row, its first chat model per API (`runtime-js`'s fixture).
const BUILTIN_MODELS: &str =
    include_str!("../../../../runtime-js/test/fixtures/providers/builtin-models.json");

/// Stores Anthropic's first catalog model at level `off` as data directory `data`'s default
/// model, as the user's first pick would (spec C5: with none stored, nothing is guessed and a
/// fresh data directory has no conversation to run a turn in). These tests mock Anthropic.
#[allow(dead_code)] // Not every test binary uses it.
pub fn store_default(data: &std::path::Path) {
    let all: serde_json::Value = serde_json::from_str(BUILTIN_MODELS).unwrap();
    let model = all
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "anthropic")
        .and_then(|r| r["models"][0]["id"].as_str())
        .expect("anthropic ships")
        .to_owned();
    let value =
        serde_json::json!({"provider": "anthropic", "modelId": model, "thinkingLevel": "off"});
    let dir = pidroid_core::datadir::DataDir::open(data.to_path_buf()).unwrap();
    pidroid_core::policy::PolicyStore::in_data_dir(std::sync::Arc::new(dir))
        .unwrap()
        .execute_for_test(&format!(
            "INSERT INTO settings(key, value_json) VALUES ('agent.default', '{value}')"
        ))
        .unwrap();
}
