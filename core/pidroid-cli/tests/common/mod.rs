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
