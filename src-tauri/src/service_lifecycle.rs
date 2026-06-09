// Service lifecycle Tauri commands — Phase 6 Task 5d.
//
// ## Overview
//
// These commands let the UI thread manage the Android foreground AgentService
// and bridge Pi RPC messages between the UI WebView and the service WebView.
//
// ## Commands
//
//   get_agent_service_status() → AgentServiceStatus
//     Queries whether AgentService is running and whether the agent worker
//     inside it has finished booting (i.e. emitted "worker_ready").
//
//   start_agent_service() → ()
//     Calls Context.startForegroundService(AgentService) via JNI.
//
//   stop_agent_service() → ()
//     Calls Context.stopService(AgentService) via JNI and clears AGENT_WORKER_READY.
//
//   agent_send(msg: String) → ()
//     UI → service WebView relay. Pushes `msg` to AGENT_SEND_QUEUE (service_ipc.rs).
//     AgentService polls the queue on a 100 ms timer (pollAgentSendMessages JNI
//     export) and calls window.__agentBridgeRecv(msg) in the service WebView.
//
//   agent_recv(msg: String) → ()
//     Service WebView → UI relay. The service WebView calls this via TauriIpcBridge.
//     Rust emits a "agent_bridge_msg" Tauri event to the main window.
//     Also detects "worker_ready" to set AGENT_WORKER_READY.
//
// ## JNI strategy for start/stop/status
//
// MainWebViewHolder.kt exposes companion object `@JvmStatic` methods:
//   - startAgentService()
//   - stopAgentService()
//   - getAgentServiceRunning(): Boolean
//
// Rust calls these via JNI using the JavaVM handle captured in `JVM_STORE`
// (service_ipc.rs) when AgentService first calls getServiceInvokeKey().
//
// On non-Android targets every command is a cheap no-op so the desktop dev
// flow works unchanged. App.tsx gates the service path behind a platform check.

use tauri::{AppHandle, Emitter};

use crate::service_ipc::{AGENT_OVERLAY_PERMISSION_DENIED, AGENT_SEND_QUEUE, AGENT_SERVICE_RUNNING, AGENT_WORKER_READY};

/// Status of the Android foreground AgentService.
#[derive(serde::Serialize, Debug)]
pub struct AgentServiceStatus {
    /// Whether AgentService is currently running.
    pub running: bool,
    /// Whether the service WebView has fully booted the agent worker.
    /// False while the worker is still initialising (between service start and
    /// the first "worker_ready" message from the service WebView).
    pub agent_ready: bool,
    /// True when the service is running but the hidden WebView could not be created
    /// because SYSTEM_ALERT_WINDOW is not granted. App.tsx uses this to fall back
    /// immediately and show the permission dialog.
    pub overlay_permission_denied: bool,
}

/// Get the current AgentService status.
///
/// On Android: reads `AGENT_SERVICE_RUNNING` (set by `AgentService.onCreate` via JNI)
/// and `AGENT_WORKER_READY` (set by `agent_recv` when the worker emits "worker_ready").
/// Both are Rust-side atomics — no JNI round-trip required. This means the command
/// succeeds immediately after app mount, even before `JVM_STORE` is captured.
///
/// On non-Android: always returns `{ running: false, agent_ready: false }`.
#[tauri::command]
pub fn get_agent_service_status(_app: AppHandle) -> Result<AgentServiceStatus, String> {
    #[cfg(target_os = "android")]
    {
        let running = AGENT_SERVICE_RUNNING.load(std::sync::atomic::Ordering::Acquire);
        let agent_ready =
            running && AGENT_WORKER_READY.load(std::sync::atomic::Ordering::Acquire);
        let overlay_permission_denied =
            running && AGENT_OVERLAY_PERMISSION_DENIED.load(std::sync::atomic::Ordering::Acquire);
        Ok(AgentServiceStatus { running, agent_ready, overlay_permission_denied })
    }
    #[cfg(not(target_os = "android"))]
    {
        Ok(AgentServiceStatus { running: false, agent_ready: false, overlay_permission_denied: false })
    }
}

/// Start the Android foreground AgentService.
///
/// On Android: calls `MainWebViewHolder.startAgentService()` via JNI, which
/// calls `Context.startForegroundService(Intent(ctx, AgentService::class.java))`.
///
/// If `JVM_STORE` is not yet initialised (i.e. `AgentService.notifyServiceStarted`
/// hasn't been called yet), this is a silent no-op. In that case `MainActivity.onCreate`
/// has already called `MainWebViewHolder.startAgentService()` directly from Kotlin,
/// so the service will start without needing this Tauri command to do anything.
/// App.tsx will observe `running = true` via `get_agent_service_status` once
/// `AGENT_SERVICE_RUNNING` is set by `notifyServiceStarted`.
///
/// On non-Android: no-op.
#[tauri::command]
pub fn start_agent_service(_app: AppHandle) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        jni_start_service_if_jvm_ready()
    }
    #[cfg(not(target_os = "android"))]
    {
        Ok(())
    }
}

/// Stop the Android foreground AgentService.
///
/// On Android: calls `MainWebViewHolder.stopAgentService()` via JNI and clears
/// both `AGENT_WORKER_READY` and `AGENT_SERVICE_RUNNING`.
/// On non-Android: no-op.
#[tauri::command]
pub fn stop_agent_service(_app: AppHandle) -> Result<(), String> {
    AGENT_WORKER_READY.store(false, std::sync::atomic::Ordering::Release);
    AGENT_SERVICE_RUNNING.store(false, std::sync::atomic::Ordering::Release);
    AGENT_OVERLAY_PERMISSION_DENIED.store(false, std::sync::atomic::Ordering::Release);
    #[cfg(target_os = "android")]
    {
        jni_stop_service()
    }
    #[cfg(not(target_os = "android"))]
    {
        Ok(())
    }
}

/// Soft limit for AGENT_SEND_QUEUE. Under normal single-session LLM streaming
/// the queue never exceeds a handful of entries (100 ms poll interval, each
/// agent_send call enqueues one message). 1000 entries indicates a sustained
/// backlog — likely a stalled service WebView or a poll-loop regression. We log
/// a warning but still enqueue so the caller is not blocked.
const AGENT_SEND_QUEUE_SOFT_LIMIT: usize = 1000;

/// Relay a Pi RPC message from the UI WebView to the service WebView.
///
/// Pushes `msg` to AGENT_SEND_QUEUE. AgentService's Kotlin poll loop drains
/// this queue (via `pollAgentSendMessages` JNI export in service_ipc.rs) every
/// ~100 ms and delivers each message to the service WebView via:
///   `agentWebView.evaluateJavascript("window.__agentBridgeRecv(<msg>)", null)`
#[tauri::command]
pub fn agent_send(_app: AppHandle, msg: String) -> Result<(), String> {
    let mut q = AGENT_SEND_QUEUE
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if q.len() >= AGENT_SEND_QUEUE_SOFT_LIMIT {
        eprintln!(
            "agent_send: AGENT_SEND_QUEUE has {} entries (soft limit {}). \
             Service WebView may not be draining — check AgentService poll loop.",
            q.len(),
            AGENT_SEND_QUEUE_SOFT_LIMIT,
        );
    }
    q.push(msg);
    Ok(())
}

/// Update the persistent foreground notification to show the current session name.
///
/// On Android: calls `AgentService.updateNotification(title, text)` via JNI.
/// This refreshes the existing notification in-place (no sound/vibration) so
/// the user can see which session is active while the app is backgrounded.
///
/// On non-Android: no-op (desktop has no foreground service).
#[tauri::command]
pub fn update_agent_notification(title: String, text: String) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        jni_update_notification(title, text)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (title, text);
        Ok(())
    }
}

/// Relay a Pi RPC message from the service WebView to the UI WebView.
///
/// Called by the service WebView's agent bridge (agent-only-entry.ts invokes
/// `agent_recv` via TauriIpcBridge → Rust). Emits a "agent_bridge_msg" Tauri
/// event on the main window so the UI's `listen("agent_bridge_msg")` handler
/// receives it.
///
/// Also detects the "worker_ready" handshake and sets AGENT_WORKER_READY so
/// `get_agent_service_status` can report `agent_ready: true`.
#[tauri::command]
pub fn agent_recv(app: AppHandle, msg: String) -> Result<(), String> {
    // Detect worker_ready handshake — Pi RPC wire format: { "type": "worker_ready" }
    if msg.contains("\"worker_ready\"") {
        AGENT_WORKER_READY.store(true, std::sync::atomic::Ordering::Release);
    }
    app.emit("agent_bridge_msg", msg).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// Android JNI helpers
// ---------------------------------------------------------------------------

/// Get a JNI environment attached to the current thread, using the JavaVM
/// stored in JVM_STORE (captured from getServiceInvokeKey).
#[cfg(target_os = "android")]
fn with_jvm<F, T>(f: F) -> Result<T, String>
where
    F: FnOnce(&mut jni::JNIEnv<'_>) -> Result<T, String>,
{
    let vm_ptr = {
        let guard = crate::service_ipc::JVM_STORE
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        match guard.as_ref() {
            Some(jvmptr) => jvmptr.0,
            None => return Err(
                "[service_lifecycle] JVM not yet initialised. \
                 AgentService must call getServiceInvokeKey() before lifecycle commands."
                    .to_string()
            ),
        }
    };

    // SAFETY: vm_ptr is captured from a valid JNI call and lives for the
    // process lifetime (Android JVM is a process singleton).
    let vm = unsafe { jni::JavaVM::from_raw(vm_ptr) }.map_err(|e| e.to_string())?;
    let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
    f(&mut env)
}

/// Call `MainWebViewHolder.startAgentService()` via JNI if the JVM is available.
///
/// Unlike `with_jvm` (which returns `Err` when JVM isn't initialised), this
/// function returns `Ok(())` when `JVM_STORE` is not yet set. That is safe
/// because `MainActivity.onCreate()` already started AgentService directly via
/// Kotlin, so the service will start even without this JNI call. App.tsx will
/// eventually see `running = true` once `AGENT_SERVICE_RUNNING` is set by
/// `notifyServiceStarted`.
#[cfg(target_os = "android")]
fn jni_start_service_if_jvm_ready() -> Result<(), String> {
    // Check if JVM is available; if not, return Ok — service is already started from Kotlin.
    {
        let guard = crate::service_ipc::JVM_STORE
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            // JVM not yet captured — no-op. MainActivity already called
            // MainWebViewHolder.startAgentService() from Kotlin.
            return Ok(());
        }
    }
    with_jvm(|env| {
        let cls = env
            .find_class("app/pidroid/MainWebViewHolder")
            .map_err(|e| e.to_string())?;
        env.call_static_method(cls, "startAgentService", "()V", &[])
            .map_err(|e| e.to_string())?;
        Ok(())
    })
}

/// Call `MainWebViewHolder.stopAgentService()` via JNI.
#[cfg(target_os = "android")]
fn jni_stop_service() -> Result<(), String> {
    with_jvm(|env| {
        let cls = env
            .find_class("app/pidroid/MainWebViewHolder")
            .map_err(|e| e.to_string())?;
        env.call_static_method(cls, "stopAgentService", "()V", &[])
            .map_err(|e| e.to_string())?;
        Ok(())
    })
}

/// Call `AgentService.updateNotification(title, text)` via JNI.
///
/// `AgentService.updateNotification` is a `@JvmStatic` companion method that
/// looks up the live service instance and calls `refreshNotification(title, text)`.
///
/// Uses the pre-cached `AGENT_SERVICE_CLASS` global ref (set by `notifyServiceStarted`
/// on the Android main thread) to avoid `find_class` failures on Tokio threads
/// (bootstrap class loader does not have app classes).
///
/// Returns `Ok(())` silently if the JVM or class ref is not yet available (the service
/// hasn't started yet, e.g. called during early app boot). The notification will be
/// updated once the session name is known and the service is running.
#[cfg(target_os = "android")]
fn jni_update_notification(title: String, text: String) -> Result<(), String> {
    use crate::service_ipc::AGENT_SERVICE_CLASS;

    // Check both JVM and class ref availability. If either is missing, the service
    // hasn't started yet — treat as a no-op.
    let cls_raw = {
        let guard = AGENT_SERVICE_CLASS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        match guard.as_ref() {
            Some(r) => r.0,
            None => return Ok(()), // Service not started yet — silent no-op.
        }
    };

    with_jvm(|env| {
        // SAFETY: cls_raw is a JNI global reference that lives for the process
        // lifetime. Valid on any thread.
        let cls = unsafe { jni::objects::JClass::from_raw(cls_raw) };
        let j_title = env.new_string(&title).map_err(|e| e.to_string())?;
        let j_text = env.new_string(&text).map_err(|e| e.to_string())?;
        env.call_static_method(
            cls,
            "updateNotification",
            "(Ljava/lang/String;Ljava/lang/String;)V",
            &[
                jni::objects::JValue::Object(j_title.as_ref()),
                jni::objects::JValue::Object(j_text.as_ref()),
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })
}

/// Open the Android overlay permission settings page for this app.
///
/// On Android: calls `MainWebViewHolder.openOverlaySettings()` via JNI, which
/// fires `Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, Uri.parse("package:app.pidroid"))`.
/// The user lands directly on the "Display over other apps" toggle for PiDroid.
///
/// On non-Android: no-op (the button that calls this is only rendered on Android).
#[tauri::command]
pub fn open_overlay_settings(_app: AppHandle) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        with_jvm(|env| {
            let cls = env
                .find_class("app/pidroid/MainWebViewHolder")
                .map_err(|e| e.to_string())?;
            env.call_static_method(cls, "openOverlaySettings", "()V", &[])
                .map_err(|e| e.to_string())?;
            Ok(())
        })
    }
    #[cfg(not(target_os = "android"))]
    {
        Ok(())
    }
}
