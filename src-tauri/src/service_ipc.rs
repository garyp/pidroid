// Service WebView IPC bridge — Phase 6 Task 5c (revised: direct Rust dispatch).
//
// # Problem
//
// AgentService hosts a raw Android WebView (not a Wry-managed window) that
// loads agent-only.html and boots the Pi agent worker. Raw Android WebViews
// do not receive Wry's `__TAURI_INTERNALS__` init script, so the agent worker
// cannot call Tauri commands (Stronghold, fs_*, llm_request, etc.).
//
// # Solution (direct Rust dispatch — survives main Activity destruction)
//
// We install a JS `__TAURI_INTERNALS__` stub in agent-only-entry.ts that
// forwards every invoke() call through a `TauriIpcBridge` JavascriptInterface
// registered on the service WebView. The bridge calls the JNI function
// `Java_app_pidroid_AgentService_serviceInvoke` which dispatches **directly**
// to the registered Tauri command handlers via the main Wry WebView's
// `on_message` path — no round-trip through the main Activity WebView's JS.
//
// # Why not the proxy approach (5c original)
//
// The original 5c implementation routed IPC calls through the main WebView's
// JS context (`Rust.ipc("0", url, message)`), which required `MainWebViewHolder`
// to hold a live reference to the main Activity's WebView. When Android destroys
// the main Activity under memory pressure (while the foreground service keeps
// running), that reference becomes stale — and the proxy path breaks.
//
// Direct Rust dispatch requires only `SERVICE_APP_HANDLE` (set once at Tauri
// setup time and valid for the entire process lifetime) and `SERVICE_JAVA_VM`
// (stored in `JVM_STORE`, captured from the first JNI call). Neither depends
// on the main Activity being alive.
//
// # Invoke key bootstrap
//
// The Tauri invoke_key is generated once per app launch and validated by
// `Webview::on_message`. We store it in `SERVICE_INVOKE_KEY` during the Tauri
// setup hook (see lib.rs). AgentService retrieves it via the JNI function
// `Java_app_pidroid_AgentService_getServiceInvokeKey` and injects it into the
// service WebView's JS context before any IPC calls are made. It is also
// embedded in each synthesised `InvokeRequest` for the ACL check.
//
// # Command coverage
//
// All commands are handled because we call `webview.on_message()` on the real
// Wry "main" WebView, which has the full registered invoke_handler and all
// plugins (including tauri-plugin-stronghold). The "main" window's ACL
// (capabilities/default.json) grants `stronghold:default`, `fs_*`, etc. — the
// same ACL that the main app WebView uses.
//
// Dispatched via the main webview's on_message (plugin "" = app commands):
//   fs_read_bytes, fs_write_bytes, fs_mkdir, fs_readdir, fs_stat,
//   fs_remove, fs_exists, fs_realpath, fs_copy_in, read_resource,
//   llm_request, llm_set_active_provider,
//   approval_request, approval_grant, approval_revoke,
//   platform_info, get_current_deep_link,
//   oauth_open_url, oauth_token_exchange, oauth_token_refresh,
//   agent_recv (service → UI relay)
//
// Plugin commands (plugin "stronghold"):
//   initialize, destroy, save, create_client, load_client,
//   get_store_record, save_store_record, remove_store_record,
//   save_secret, remove_secret, execute_procedure
//
// Plugin commands (plugin "file-downloader") — Task 1, ACL granted via
// `file-downloader:default` in capabilities/default.json:
//   start_download, watch_download, list_downloads, cancel_download,
//   remove_download, sha256, get_downloads_root
//
// Plugin commands (plugin "local-llm") — Task 3, ACL granted via
// `local-llm:default` in capabilities/default.json:
//   load_model, generate, cancel_generation, unload_model, status
//
// Both plugins dispatch through the exact same mechanism as "stronghold"
// above — `webview.on_message()` on the real Wry "main" WebView, no
// service-plugin-specific code path — so nothing in this file changed to
// add them; only the ACL entries (Tasks 1/3) and the Task 8 provider
// extension (`src/extensions-default/local-model-provider.ts`) that calls
// them via `invoke()` are new. `generate`/`start_download`/`watch_download`
// carry a `Channel` (`onEvent`) argument like `llm_request` above; channel
// events flow back over the same direct-dispatch responder path as any
// other command result.
//
// Any unregistered command is rejected by the invoke handler with an error.
//
// # Result delivery
//
// When the Tauri command completes (on a Tokio worker thread), the
// `OwnedInvokeResponder` closure attaches to the JVM via `JVM_STORE` /
// `JavaVM::attach_current_thread` and calls the static Kotlin method
// `AgentService.onDirectIpcResult(callId, ok, json)`, which in turn calls
// `onServiceIpcResult` on the live AgentService instance (if any) to forward
// the result to the service WebView via `evaluateJavascript`.
//
// Security note: the invoke_key is injected only into the service WebView by
// our own Kotlin code. It is not exposed to arbitrary web pages. The security
// boundary remains in Rust (fs_bridge sandbox, approval_policy, LLM allowlist).

use std::sync::OnceLock;

/// Per-launch Tauri invoke key. Set once during Tauri's setup hook in lib.rs.
/// AgentService's JNI function reads this to inject the key into the service WebView
/// and to construct `InvokeRequest`s for direct Rust dispatch.
pub static SERVICE_INVOKE_KEY: OnceLock<String> = OnceLock::new();

/// The main Tauri `AppHandle`. Set once during Tauri's setup hook in lib.rs.
/// Used by `Java_app_pidroid_AgentService_serviceInvoke` to look up the "main"
/// Wry WebView and call `on_message` for direct command dispatch without any
/// round-trip through the main Activity's WebView.
///
/// `AppHandle<tauri::Wry>` is `Send + Sync`, so it is safe to store in a static.
#[cfg(target_os = "android")]
pub static SERVICE_APP_HANDLE: OnceLock<tauri::AppHandle<tauri::Wry>> = OnceLock::new();

/// Agent-worker ready flag. Set by `agent_recv` when it detects a "worker_ready"
/// message from the service WebView. Cleared by `stop_agent_service`.
/// Read by `get_agent_service_status` to report `agent_ready`.
pub static AGENT_WORKER_READY: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Service running flag. Set by `Java_app_pidroid_AgentService_notifyServiceStarted`
/// (called from `AgentService.onCreate()`) and cleared by
/// `Java_app_pidroid_AgentService_notifyServiceStopped` (called from `AgentService.onDestroy()`).
///
/// Using a Rust-side atomic avoids the JNI round-trip to `ActivityManager.getRunningServices()`
/// that `jni_get_service_running()` uses. More importantly, `notifyServiceStarted` also
/// captures `JVM_STORE` early — before `getServiceInvokeKey()` is called — so that
/// `get_agent_service_status` and `start_agent_service` can make JNI calls immediately
/// after app mount without hitting "JVM not yet initialised" errors.
pub static AGENT_SERVICE_RUNNING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Set to `true` when `AgentService.createHiddenWebView()` cannot proceed because
/// SYSTEM_ALERT_WINDOW is not granted. App.tsx reads this via `get_agent_service_status`
/// to fall back immediately instead of waiting the full 15-second timeout.
/// Reset to `false` in `notifyServiceStarted` so each new service start is fresh.
pub static AGENT_OVERLAY_PERMISSION_DENIED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Pending messages queued by `agent_send` (UI → service WebView).
///
/// AgentService polls this queue by calling the
/// `Java_app_pidroid_AgentService_pollAgentSendMessages` JNI export on a
/// per-frame timer. Polled messages are delivered to the service WebView via
/// evaluateJavascript("window.__agentBridgeRecv(msg)").
///
/// Using a polling queue avoids needing to call Kotlin from Rust (which would
/// require storing a JavaVM handle directly). The polling interval is set by
/// AgentService (see poll loop in AgentService.kt).
pub static AGENT_SEND_QUEUE: std::sync::Mutex<Vec<String>> =
    std::sync::Mutex::new(Vec::new());

/// Newtype wrapping a raw JavaVM pointer so we can store it in a `Mutex` static.
///
/// # Safety
/// `*mut jni::sys::JavaVM` is a pointer to a process-global JVM structure.
/// The JNI specification guarantees that `JavaVM` is usable from any thread,
/// so both `Send` and `Sync` are sound here. Access is serialised by the
/// surrounding `Mutex`, so aliasing is never possible.
#[cfg(target_os = "android")]
pub struct JvmPtr(pub *mut jni::sys::JavaVM);
#[cfg(target_os = "android")]
unsafe impl Send for JvmPtr {}
#[cfg(target_os = "android")]
unsafe impl Sync for JvmPtr {}

/// Android JavaVM handle, captured once when
/// `Java_app_pidroid_AgentService_getServiceInvokeKey` is first called.
/// Service lifecycle JNI helpers (service_lifecycle.rs) use this to attach
/// threads and call Kotlin static methods without ndk-context.
///
/// Stored as a `JvmPtr` newtype so the `Mutex` can be declared `Sync`
/// (raw pointers are not `Send`, but `JvmPtr` provides the needed impl).
#[cfg(target_os = "android")]
pub static JVM_STORE: std::sync::Mutex<Option<JvmPtr>> =
    std::sync::Mutex::new(None);

/// Newtype wrapping a raw JNI global reference (jobject) for safe cross-thread storage.
///
/// JNI global references remain valid across threads and until explicitly deleted.
/// We store the `AgentService` class global ref here so `deliver_direct_result` can
/// use it from Tokio threads without calling `find_class`, which only works with the
/// app class loader (available on the thread that first loaded the class, not on
/// arbitrary Tokio threads).
#[cfg(target_os = "android")]
pub struct GlobalClassRef(pub jni::sys::jobject);
#[cfg(target_os = "android")]
unsafe impl Send for GlobalClassRef {}
#[cfg(target_os = "android")]
unsafe impl Sync for GlobalClassRef {}

/// Global reference to the `app.pidroid.AgentService` JNI class.
///
/// Set once during `Java_app_pidroid_AgentService_notifyServiceStarted` (called from
/// `AgentService.onCreate`) and also during `Java_app_pidroid_AgentService_getServiceInvokeKey`.
/// Both run on the Android main thread where the app class loader is available.
/// `deliver_direct_result` and `jni_update_notification` use this ref on Tokio threads
/// to avoid `find_class` failures that occur when the bootstrap class loader is active.
#[cfg(target_os = "android")]
pub static AGENT_SERVICE_CLASS: std::sync::Mutex<Option<GlobalClassRef>> =
    std::sync::Mutex::new(None);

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
/// Also captures the JavaVM on first call so that service_lifecycle.rs can
/// make Kotlin JNI calls without depending on ndk-context.
///
/// # Safety
/// Safe to call from any thread. `OnceLock::get` is lock-free after
/// initialization.
#[cfg(target_os = "android")]
#[no_mangle]
pub unsafe extern "C" fn Java_app_pidroid_AgentService_getServiceInvokeKey(
    mut env: jni::JNIEnv,
    _class: jni::objects::JClass,
) -> jni::sys::jstring {
    // Capture the JavaVM on first call. Subsequent calls are no-ops (already set).
    if let Ok(mut guard) = JVM_STORE.lock() {
        if guard.is_none() {
            if let Ok(vm) = env.get_java_vm() {
                *guard = Some(JvmPtr(vm.get_java_vm_pointer()));
            }
        }
    }

    // Cache a global reference to `AgentService` class while we're on the Android
    // main thread where the app class loader is active. `deliver_direct_result`
    // runs on Tokio threads that only have the bootstrap class loader, so
    // `find_class("app/pidroid/AgentService")` fails there. Using a pre-cached
    // global ref avoids this.
    if let Ok(mut guard) = AGENT_SERVICE_CLASS.lock() {
        if guard.is_none() {
            // A failed find_class leaves the throwable PENDING, and this is a
            // native method returning into Kotlin — a pending exception here is
            // rethrown on the caller's thread (the main looper), which is a
            // process kill. Clear it in the else arm so a miss stays a miss.
            match env.find_class("app/pidroid/AgentService") {
                Ok(cls) => {
                    if let Ok(global_ref) = env.new_global_ref(cls) {
                        *guard = Some(GlobalClassRef(global_ref.as_raw()));
                        // Prevent the global_ref destructor from deleting the JNI ref
                        // — we want it to live for the process lifetime.
                        std::mem::forget(global_ref);
                    }
                }
                Err(_) => crate::jni_util::clear_pending_exception(&env),
            }
        }
    }

    let key = SERVICE_INVOKE_KEY.get().map(|k| k.as_str()).unwrap_or("");
    env.new_string(key)
        .expect("service_ipc: failed to create JString for invoke key")
        .into_raw()
}

/// JNI function: `AgentService.notifyServiceStarted()`.
///
/// Called from `AgentService.onCreate()` via:
/// ```kotlin
/// private external fun notifyServiceStarted()
/// ```
///
/// Sets `AGENT_SERVICE_RUNNING = true` and captures the `JavaVM` in `JVM_STORE`
/// if it hasn't been captured yet. Capturing the JVM here (in `onCreate`, which
/// runs on the Android main thread) ensures that `get_agent_service_status` and
/// `start_agent_service` can make JNI calls from App.tsx immediately after mount,
/// without hitting "JVM not yet initialised" errors that occurred when those commands
/// ran before `getServiceInvokeKey()` was called.
///
/// Also caches the `AgentService` class global reference if not already cached.
///
/// # Safety
/// Safe to call from any thread. `OnceLock::get` is lock-free after initialization.
#[cfg(target_os = "android")]
#[no_mangle]
pub unsafe extern "C" fn Java_app_pidroid_AgentService_notifyServiceStarted(
    mut env: jni::JNIEnv,
    _class: jni::objects::JClass,
) {
    // Set the service running flag.
    AGENT_SERVICE_RUNNING.store(true, std::sync::atomic::Ordering::Release);
    // Reset permission-denied flag so a re-launch after granting the permission works.
    AGENT_OVERLAY_PERMISSION_DENIED.store(false, std::sync::atomic::Ordering::Release);

    // Capture the JavaVM on first call (may already be set from getServiceInvokeKey).
    if let Ok(mut guard) = JVM_STORE.lock() {
        if guard.is_none() {
            if let Ok(vm) = env.get_java_vm() {
                *guard = Some(JvmPtr(vm.get_java_vm_pointer()));
            }
        }
    }

    // Cache the AgentService class global ref while on the Android main thread.
    if let Ok(mut guard) = AGENT_SERVICE_CLASS.lock() {
        if guard.is_none() {
            // A failed find_class leaves the throwable PENDING, and this is a
            // native method returning into Kotlin — a pending exception here is
            // rethrown on the caller's thread (the main looper), which is a
            // process kill. Clear it in the else arm so a miss stays a miss.
            match env.find_class("app/pidroid/AgentService") {
                Ok(cls) => {
                    if let Ok(global_ref) = env.new_global_ref(cls) {
                        *guard = Some(GlobalClassRef(global_ref.as_raw()));
                        std::mem::forget(global_ref);
                    }
                }
                Err(_) => crate::jni_util::clear_pending_exception(&env),
            }
        }
    }
}

/// JNI function: `AgentService.notifyServiceStopped()`.
///
/// Called from `AgentService.onDestroy()` via:
/// ```kotlin
/// private external fun notifyServiceStopped()
/// ```
///
/// Clears `AGENT_SERVICE_RUNNING` so `get_agent_service_status` returns
/// `running: false` immediately after the service stops, without needing a
/// JNI round-trip to `ActivityManager.getRunningServices()`.
///
/// # Safety
/// Safe to call from any thread.
#[cfg(target_os = "android")]
#[no_mangle]
pub unsafe extern "C" fn Java_app_pidroid_AgentService_notifyServiceStopped(
    _env: jni::JNIEnv,
    _class: jni::objects::JClass,
) {
    AGENT_SERVICE_RUNNING.store(false, std::sync::atomic::Ordering::Release);
}

/// JNI function: `AgentService.notifyOverlayPermissionDenied()`.
///
/// Called from `AgentService.createHiddenWebView()` when `canDrawOverlays()` returns
/// `false` on API 23+. Sets `AGENT_OVERLAY_PERMISSION_DENIED` so
/// `get_agent_service_status` returns `overlay_permission_denied: true`, allowing
/// App.tsx to fall back to the in-process worker immediately rather than waiting the
/// 15-second timeout.
///
/// # Safety
/// Safe to call from any thread.
#[cfg(target_os = "android")]
#[no_mangle]
pub unsafe extern "C" fn Java_app_pidroid_AgentService_notifyOverlayPermissionDenied(
    _env: jni::JNIEnv,
    _class: jni::objects::JClass,
) {
    AGENT_OVERLAY_PERMISSION_DENIED.store(true, std::sync::atomic::Ordering::Release);
}

/// JNI function: `AgentService.pollAgentSendMessages()` → `String`.
///
/// Called from Kotlin on a periodic timer (see AgentService.kt poll loop).
/// Returns a JSON array of pending messages that the UI pushed via `agent_send`.
/// Drains the queue atomically — messages returned here are removed.
///
/// Kotlin iterates the array and calls:
///   `agentWebView.evaluateJavascript("window.__agentBridgeRecv(<msg>)", null)`
/// for each element.
///
/// Returns `"[]"` (empty JSON array) if there are no pending messages.
///
/// # Safety
/// Safe to call from any thread.
#[cfg(target_os = "android")]
#[no_mangle]
pub unsafe extern "C" fn Java_app_pidroid_AgentService_pollAgentSendMessages(
    env: jni::JNIEnv,
    _class: jni::objects::JClass,
) -> jni::sys::jstring {
    let msgs: Vec<String> = {
        let mut q = AGENT_SEND_QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *q)
    };
    let json = if msgs.is_empty() {
        "[]".to_string()
    } else {
        serde_json::to_string(&msgs).unwrap_or_else(|_| "[]".to_string())
    };
    env.new_string(json)
        .expect("service_ipc: failed to create JString for agent send messages")
        .into_raw()
}

/// JNI function: `AgentService.serviceInvoke(callId, cmd, payloadJson)`.
///
/// Called from the Kotlin `TauriIpcBridge.invoke()` JavascriptInterface when the
/// service WebView's `__TAURI_INTERNALS__` stub makes a Tauri IPC call.
///
/// This replaces the original 5c proxy approach (`Rust.ipc("0", url, message)`
/// routed through the main Activity WebView's JS). Instead, this function
/// dispatches **directly** to the registered Tauri command handlers via the main
/// Wry `Webview::on_message` — no round-trip through JS or the main Activity.
///
/// **Survival guarantee:** only `SERVICE_APP_HANDLE` (process-lifetime) and
/// `JVM_STORE` (captured at first JNI call) are required — both survive main
/// Activity destruction.
///
/// # Arguments
///
/// - `call_id`      — opaque string matching the JS-side pending call (UUID from
///                    `service-tauri-internals.ts`).
/// - `cmd`          — full Tauri command string:
///                    `"fs_read_bytes"` or `"plugin:stronghold|initialize"`.
/// - `payload_json` — JSON-encoded argument object for the command (the `args`
///                    parameter from `invoke(cmd, args)`).
///
/// # Result delivery
///
/// When the Tauri command completes (on any thread), the `OwnedInvokeResponder`
/// closure calls `deliver_direct_result(call_id, ok, json)` which attaches to
/// the JVM and invokes `AgentService.onDirectIpcResult(callId, ok, json)` —
/// a static Kotlin method that routes the result to the live service instance's
/// `onServiceIpcResult`, which calls `evaluateJavascript` on the service WebView.
///
/// # Fail-fast on unknown commands
///
/// If `SERVICE_APP_HANDLE` is not set or the main WebView is unavailable, an
/// error is delivered immediately (no silent no-op). This mirrors the project's
/// "fail fast, fail clear" guideline.
///
/// # Safety
/// Safe to call from any JNI thread.
#[cfg(target_os = "android")]
#[no_mangle]
pub unsafe extern "C" fn Java_app_pidroid_AgentService_serviceInvoke(
    mut env: jni::JNIEnv,
    _class: jni::objects::JClass,
    call_id: jni::objects::JString,
    cmd: jni::objects::JString,
    payload_json: jni::objects::JString,
) {
    use tauri::Manager as _;
    use tauri::ipc::{CallbackFn, InvokeBody, InvokeResponse, InvokeResponseBody};

    // Capture the JavaVM on first call (may already be set from getServiceInvokeKey).
    if let Ok(mut guard) = JVM_STORE.lock() {
        if guard.is_none() {
            if let Ok(vm) = env.get_java_vm() {
                *guard = Some(JvmPtr(vm.get_java_vm_pointer()));
            }
        }
    }

    // Decode JString arguments — fail fast if JNI gives us garbage.
    //
    // Each Err arm clears before returning: this is a native method returning
    // into Kotlin, so a pending exception is rethrown on the caller's thread —
    // the main looper — which is a process kill. Same mechanism the two
    // find_class sites above guard against. GetStringUTFChars throwing
    // OutOfMemoryError is the realistic (if rare) trigger.
    let call_id: String = match env.get_string(&call_id) {
        Ok(s) => s.into(),
        Err(e) => {
            eprintln!("service_ipc: serviceInvoke: invalid call_id JString: {e:?}");
            crate::jni_util::clear_pending_exception(&env);
            return;
        }
    };
    let cmd: String = match env.get_string(&cmd) {
        Ok(s) => s.into(),
        Err(e) => {
            eprintln!("service_ipc: serviceInvoke: invalid cmd JString: {e:?}");
            crate::jni_util::clear_pending_exception(&env);
            return;
        }
    };
    let payload_json_str: String = match env.get_string(&payload_json) {
        Ok(s) => s.into(),
        Err(e) => {
            eprintln!("service_ipc: serviceInvoke: invalid payload_json JString: {e:?}");
            crate::jni_util::clear_pending_exception(&env);
            return;
        }
    };

    eprintln!("service_ipc: serviceInvoke callId={call_id} cmd={cmd}");

    // Validate and parse the payload as JSON.
    let payload_value: serde_json::Value =
        if payload_json_str.is_empty() || payload_json_str == "null" {
            serde_json::Value::Object(Default::default())
        } else {
            match serde_json::from_str(&payload_json_str) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!(
                        "service_ipc: serviceInvoke: invalid payload JSON \
                         callId={call_id} cmd={cmd}: {e}"
                    );
                    deliver_direct_result(&call_id, false, &format!("service_ipc: invalid payload JSON: {e}"));
                    return;
                }
            }
        };

    // Retrieve the AppHandle — set during Tauri's setup hook.
    let app = match SERVICE_APP_HANDLE.get() {
        Some(a) => a.clone(),
        None => {
            eprintln!(
                "service_ipc: serviceInvoke: SERVICE_APP_HANDLE not set \
                 (Tauri setup race?). Dropping callId={call_id}"
            );
            deliver_direct_result(&call_id, false, "service_ipc: Tauri AppHandle not initialised");
            return;
        }
    };

    // Retrieve the invoke key — embedded in every InvokeRequest for ACL validation.
    let invoke_key = match SERVICE_INVOKE_KEY.get() {
        Some(k) => k.clone(),
        None => {
            eprintln!(
                "service_ipc: serviceInvoke: SERVICE_INVOKE_KEY not set. \
                 Dropping callId={call_id}"
            );
            deliver_direct_result(&call_id, false, "service_ipc: invoke key not initialised");
            return;
        }
    };

    // Retrieve the "main" Wry WebView — routing through it gives us the correct
    // ACL context (capabilities/default.json, "main" window) and the full plugin
    // invoke_handler (including tauri-plugin-stronghold).
    let webview = match app.get_webview_window("main") {
        Some(wv) => wv,
        None => {
            eprintln!(
                "service_ipc: serviceInvoke: 'main' Wry WebView not found. \
                 Dropping callId={call_id}"
            );
            deliver_direct_result(&call_id, false, "service_ipc: main WebView not available");
            return;
        }
    };

    // Construct the InvokeRequest. The callback/error IDs (0/1) are placeholders;
    // the OwnedInvokeResponder closure below receives InvokeResponse directly
    // and never touches format_callback, so the IDs are never used as JS callback IDs.
    let request = tauri::webview::InvokeRequest {
        cmd: cmd.clone(),
        callback: CallbackFn(0),
        error: CallbackFn(1),
        // `http://tauri.localhost/` is recognised as a local origin by Wry on Android.
        url: "http://tauri.localhost/".parse().expect("static URL is valid"),
        // Binary bodies arrive as {"__pidroidRawBase64": ...} JSON (wrapped by
        // wrapServiceInvokeArgs / wrapBinaryInvokeBody on the JS side) and are
        // unwrapped at the command level by invoke_body_bytes — the same
        // single unwrap point the Android main-webview path uses. No
        // pre-dispatch conversion needed here.
        body: InvokeBody::Json(payload_value),
        headers: Default::default(),
        invoke_key,
    };

    // Clone call_id for the responder closure (moves into the async closure).
    let call_id_for_responder = call_id.clone();

    // Dispatch through the main WebView's on_message. This runs the full Tauri
    // dispatch pipeline: ACL check → plugin/app command router → handler → us.
    //
    // The OwnedInvokeResponder signature is:
    //   FnOnce(Webview<R>, String, InvokeResponse, CallbackFn, CallbackFn) + Send + 'static
    //
    // The closure may be called on any thread (Tokio worker or main thread for
    // sync commands). `deliver_direct_result` handles thread-attach via JVM_STORE.
    webview.on_message(
        request,
        Box::new(move |_webview, _cmd, response, _callback, _error| {
            let (ok, json) = match response {
                InvokeResponse::Ok(body) => {
                    let json_str = match body {
                        InvokeResponseBody::Json(s) => s,
                        InvokeResponseBody::Raw(bytes) => {
                            // Encode raw bytes as a base64 JSON string. Tauri's own
                            // protocol.rs does the same when returning binary responses
                            // over the fetch bridge. The JS side receives a string.
                            use base64::Engine as _;
                            let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                            format!("\"{}\"", b64)
                        }
                    };
                    (true, json_str)
                }
                InvokeResponse::Err(err) => {
                    // InvokeError contains a serde_json::Value; convert to string.
                    let json_str = err.0.to_string();
                    (false, json_str)
                }
            };
            eprintln!(
                "service_ipc: responder callId={call_id_for_responder} ok={ok} len={}",
                json.len()
            );
            deliver_direct_result(&call_id_for_responder, ok, &json);
        }),
    );
}

/// Deliver an IPC result to the service WebView via JNI.
///
/// Calls the static Kotlin method
/// `AgentService.onDirectIpcResult(callId, ok, resultJson)` through
/// `jni_util::with_jvm`, which owns the attach and the pending-exception cleanup.
/// That method routes the result to the live `AgentService` instance (if any),
/// which then calls `evaluateJavascript("window.__tauriServiceCallback(...)")` on
/// the service WebView to resolve the pending `invoke()` Promise in JS.
///
/// Logs and gives up if the JVM is not yet captured, or if the AgentService class
/// ref has not been cached — both are early-boot states, not failures.
/// In normal operation the JVM is always available by the time any command result
/// arrives because `getServiceInvokeKey()` (called before the service WebView
/// loads) always runs before any `serviceInvoke()` call.
#[cfg(target_os = "android")]
fn deliver_direct_result(call_id: &str, ok: bool, result_json: &str) {
    // Goes through `jni_util::with_jvm` rather than attaching directly. This runs
    // on a Tokio worker thread for EVERY service-IPC result, and the Kotlin side
    // bottoms out in `WebView.evaluateJavascript`, which throws if the WebView has
    // been torn down or is touched off its own thread. A raw attach here would
    // detach with that throwable still pending, and ART turns a pending exception
    // on detach into `Process.killProcess()` — the same crash "Export JSONL" hit,
    // on the app's busiest JNI path. See the `jni_util` module docs.
    let outcome = crate::jni_util::with_jvm(|env| {
        // Use the pre-cached global class reference rather than find_class.
        // find_class("app/pidroid/AgentService") fails on Tokio threads because
        // they use the bootstrap class loader, which does not have app classes.
        // The global ref was captured on the Android main thread (in
        // Java_app_pidroid_AgentService_getServiceInvokeKey) where the app
        // class loader is active.
        let cls_raw = {
            let guard = AGENT_SERVICE_CLASS.lock().unwrap_or_else(|e| e.into_inner());
            match guard.as_ref() {
                Some(r) => r.0,
                None => {
                    return Err(
                        "AgentService class ref not yet cached (getServiceInvokeKey \
                         not called yet?)"
                            .to_string(),
                    )
                }
            }
        };
        // SAFETY: cls_raw is a JNI global reference that lives for the process
        // lifetime. The JNI global reference is valid on any thread.
        let cls = unsafe { jni::objects::JClass::from_raw(cls_raw) };
        let call_id_jstr = env.new_string(call_id).map_err(|e| e.to_string())?;
        let result_json_jstr = env.new_string(result_json).map_err(|e| e.to_string())?;
        env.call_static_method(
            &cls,
            "onDirectIpcResult",
            "(Ljava/lang/String;ZLjava/lang/String;)V",
            &[
                jni::objects::JValue::Object(call_id_jstr.as_ref()),
                jni::objects::JValue::Bool(ok as jni::sys::jboolean),
                jni::objects::JValue::Object(result_json_jstr.as_ref()),
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    });

    if let Err(e) = outcome {
        eprintln!(
            "service_ipc: deliver_direct_result: JNI call to onDirectIpcResult failed \
             callId={call_id}: {e}"
        );
    }
}

// The __pidroidRawBase64 marker's decode lives in binary_envelope.rs
// (invoke_body_bytes) — the single unwrap point for both the service path and
// the Android main-webview path — and is tested there.
