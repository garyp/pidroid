// Service WebView IPC bridge — Phase 6 Task 5c.
//
// # Problem
//
// AgentService hosts a raw Android WebView (not a Wry-managed window) that
// loads agent-only.html and boots the Pi agent worker. Raw Android WebViews
// do not receive Wry's `__TAURI_INTERNALS__` init script, so the agent worker
// cannot call Tauri commands (Stronghold, fs_*, llm_request, etc.).
//
// # Solution
//
// We install a JS `__TAURI_INTERNALS__` stub in agent-only-entry.ts that
// forwards every invoke() call through a `TauriIpcBridge` JavascriptInterface
// registered on the service WebView. The bridge calls `Rust.ipc("0", url, msg)`
// on the main app WebView (which IS registered with the Tauri IPC handler) with
// the correct `__TAURI_INVOKE_KEY__`. Responses are delivered back to the
// service WebView via `evaluateJavascript`.
//
// # Invoke key bootstrap
//
// The Tauri invoke_key is generated once per app launch and validated by
// `Webview::on_message`. We store it in `SERVICE_INVOKE_KEY` during the Tauri
// setup hook (see lib.rs). AgentService retrieves it via the JNI function
// `Java_app_pidroid_AgentService_getServiceInvokeKey` and injects it into the
// service WebView's JS context before any IPC calls are made.
//
// # Whitelist vs. re-use Tauri invoke router
//
// This implementation re-uses the Tauri invoke router (Option B from the spec).
// The TauriIpcBridge calls `Rust.ipc("0", ...)` — routing through the main
// WebView's registered IPC handler — so ALL registered commands and plugins
// (including tauri-plugin-stronghold) work automatically. The main WebView's
// ACL (capabilities/default.json) already grants the necessary permissions.
//
// Security note: the invoke_key is injected only into the service WebView by
// our own Kotlin code. It is not exposed to arbitrary web pages. The security
// boundary remains in Rust (fs_bridge sandbox, approval_policy, LLM allowlist).

use std::sync::OnceLock;

/// Per-launch Tauri invoke key. Set once during Tauri's setup hook in lib.rs.
/// AgentService's JNI function reads this to inject the key into the service WebView.
pub static SERVICE_INVOKE_KEY: OnceLock<String> = OnceLock::new();

/// JNI function: `AgentService.getServiceInvokeKey()`.
///
/// Called from Kotlin via:
/// ```kotlin
/// private external fun getServiceInvokeKey(): String
/// ```
///
/// Returns the Tauri invoke key as a UTF-8 JNI string. Returns an empty string
/// if the key hasn't been set yet (app startup race — AgentService should wait
/// for the key before creating the service WebView).
///
/// # Safety
/// Safe to call from any thread. `OnceLock::get` is lock-free after
/// initialization.
#[cfg(target_os = "android")]
#[no_mangle]
pub unsafe extern "C" fn Java_app_pidroid_AgentService_getServiceInvokeKey(
    env: jni::JNIEnv,
    _class: jni::objects::JClass,
) -> jni::sys::jstring {
    let key = SERVICE_INVOKE_KEY.get().map(|k| k.as_str()).unwrap_or("");
    env.new_string(key)
        .expect("service_ipc: failed to create JString for invoke key")
        .into_raw()
}
