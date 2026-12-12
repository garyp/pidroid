//! Test hooks only: the logic of the debug APK's in-APK fake Anytype bridge (Task 9, journey
//! J47; preflight F1). The Kotlin `FakeBridgeService` and `FakeApprovalActivity` stay thin:
//! they reach this through the debug op `anytypeFake {op}` (`jni/debug.rs`), and the desktop
//! test `anytype_fake_op_serves_small_tier` calls [`op`] directly.
//!
//! One process-wide fake: a [`McpTestServer`] serving Anytype's small tier (`/mcp/small`, the
//! read-only tools `find` and `read`, an MCP session, the bearer key) on a loopback port, on
//! its own runtime, plus the approved flag the fake approval screen sets.
//!
//! - `start` (idempotent) starts the server and answers `{"baseUrl", "key"}`;
//! - `rotate` moves it to a new port (the old one refuses connects), as Anytype does when its
//!   account restarts, and answers the same way;
//! - `approve` and `reset` set and clear the approved flag;
//! - `status` answers `{"approved", "port"}` (`port` null before `start`).
//!
//! The key is made once per process (32 hex digits) and never changes, so a reconnect after a
//! rotate gets the same key on a new port.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Value};
use test_support::{McpTestConfig, McpTestServer};

/// The endpoint path: Anytype's small tier.
pub const PATH: &str = "/mcp/small";

struct Fake {
    /// The server's own runtime: its accept and connection tasks run on its worker, whoever
    /// calls the ops.
    rt: tokio::runtime::Runtime,
    server: McpTestServer,
}

static FAKE: Mutex<Option<Fake>> = Mutex::new(None);
static APPROVED: AtomicBool = AtomicBool::new(false);
static KEY: OnceLock<String> = OnceLock::new();

/// The fake's bearer key: 16 random bytes as lowercase hex, made on first use.
fn key() -> Result<&'static str, String> {
    if let Some(k) = KEY.get() {
        return Ok(k);
    }
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| format!("random: {e}"))?;
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    Ok(KEY.get_or_init(|| hex))
}

/// One small-tier tool, read-only.
fn tool(name: &str, description: &str, param: &str) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {"type": "object", "properties": {
            param: {"type": "string"},
        }, "required": [param]},
        "annotations": {"readOnlyHint": true},
    })
}

fn config(key: &str) -> McpTestConfig {
    McpTestConfig {
        tools: vec![
            tool("find", "Find objects in the user's Anytype spaces", "query"),
            tool("read", "Read an object by its number from find", "object"),
        ],
        session: true,
        require_bearer: Some(key.to_owned()),
        path: Some(PATH.to_owned()),
        ..Default::default()
    }
}

fn answer(f: &Fake, key: &str) -> Value {
    json!({ "baseUrl": f.server.origin(), "key": key })
}

fn lock() -> std::sync::MutexGuard<'static, Option<Fake>> {
    FAKE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Starts the server unless it runs. Never call from inside a Tokio runtime (it blocks on its own).
fn ensure(fake: &mut Option<Fake>, key: &str) -> Result<(), String> {
    if fake.is_some() {
        return Ok(());
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .thread_name("anytype-fake")
        .enable_all()
        .build()
        .map_err(|e| format!("anytype fake runtime: {e}"))?;
    let server = rt.block_on(McpTestServer::start(config(key)));
    *fake = Some(Fake { rt, server });
    Ok(())
}

/// `start`: the server's base URL and key, starting it first if needed.
pub fn start() -> Result<Value, String> {
    let key = key()?;
    let mut fake = lock();
    ensure(&mut fake, key)?;
    let f = fake.as_ref().ok_or("anytype fake: not running")?;
    Ok(answer(f, key))
}

/// `rotate`: the server moves to a new port (starting first if needed); the old port refuses
/// connects once this returns.
pub fn rotate() -> Result<Value, String> {
    let key = key()?;
    let mut fake = lock();
    ensure(&mut fake, key)?;
    let f = fake.as_mut().ok_or("anytype fake: not running")?;
    f.rt.block_on(f.server.restart_on_new_port());
    Ok(answer(f, key))
}

/// `status`: `{"approved", "port"}`.
pub fn status() -> Value {
    let port = lock().as_ref().map(|f| f.server.port());
    json!({ "approved": APPROVED.load(Ordering::SeqCst), "port": port })
}

/// Runs debug op `anytypeFake {op}`.
pub fn op(op: &str) -> Result<Value, String> {
    match op {
        "start" => start(),
        "rotate" => rotate(),
        "approve" => {
            APPROVED.store(true, Ordering::SeqCst);
            Ok(status())
        }
        "reset" => {
            APPROVED.store(false, Ordering::SeqCst);
            Ok(status())
        }
        "status" => Ok(status()),
        other => Err(format!("anytypeFake: unknown op {other:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_is_32_hex_and_stable() {
        let a = key().unwrap();
        assert_eq!(a.len(), 32);
        assert!(a
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
        assert_eq!(key().unwrap(), a);
    }

    #[test]
    fn tools_are_read_only_small_tier() {
        let cfg = config("k");
        let names: Vec<_> = cfg.tools.iter().map(|t| t["name"].clone()).collect();
        assert_eq!(names, [json!("find"), json!("read")]);
        assert!(cfg
            .tools
            .iter()
            .all(|t| t["annotations"]["readOnlyHint"] == json!(true)));
        assert_eq!(cfg.path.as_deref(), Some("/mcp/small"));
        assert!(cfg.session);
        assert_eq!(cfg.require_bearer.as_deref(), Some("k"));
    }

    #[test]
    fn unknown_op_is_an_error() {
        assert!(op("nope").unwrap_err().contains("unknown op"));
    }
}
