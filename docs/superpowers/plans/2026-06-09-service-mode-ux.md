# Service Mode UX Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the silent 15-second SYSTEM_ALERT_WINDOW failure with instant detection (~300 ms), a dismissible permission banner, and a deep-link button that opens the exact Android settings page.

**Architecture:** Three layers. (1) Kotlin calls a new JNI export (`notifyOverlayPermissionDenied`) the moment `canDrawOverlays()` returns false, setting a Rust atomic. (2) A new `open_overlay_settings` Tauri command calls Kotlin via JNI to fire `Settings.ACTION_MANAGE_OVERLAY_PERMISSION`. (3) TypeScript: `waitForAgentReady()` polls the new `overlay_permission_denied` field and returns early; App.tsx shows a non-blocking banner with a "Grant" button when denial is detected, while still falling through to the in-process worker so the app remains usable.

**Tech Stack:** Kotlin, Rust (JNI, Tauri commands), TypeScript/React. Android-mandatory verification: `npm run test:android:bash`.

---

## Files

| File | Change |
|---|---|
| `src-tauri/src/service_ipc.rs` | Add `AGENT_OVERLAY_PERMISSION_DENIED` atomic + JNI export |
| `src-tauri/src/service_lifecycle.rs` | Add field to `AgentServiceStatus`, add `open_overlay_settings` command, reset atomic on stop |
| `src-tauri/src/lib.rs` | Register `open_overlay_settings` command |
| `src-tauri/android/app/src/main/java/app/pidroid/AgentService.kt` | Declare + call `notifyOverlayPermissionDenied()` when permission missing |
| `src-tauri/android/app/src/main/java/app/pidroid/MainWebViewHolder.kt` | Add `openOverlaySettings()` JVM static method |
| `src/lib/service-transport.ts` | Add `overlay_permission_denied` to `AgentServiceStatus`, export `openOverlaySettings` |
| `src/App.tsx` | Update `waitForAgentReady`, add state + banner + handler |

---

### Task 1: Add AGENT_OVERLAY_PERMISSION_DENIED atomic and JNI export to service_ipc.rs

**Files:**
- Modify: `src-tauri/src/service_ipc.rs`

This file already has `AGENT_WORKER_READY` (line 97) and `AGENT_SERVICE_RUNNING` (line 109). We add a third atomic alongside them and a new JNI export matching the same pattern as `Java_app_pidroid_AgentService_notifyServiceStopped`.

- [ ] **Step 1: Add the atomic after AGENT_SERVICE_RUNNING (around line 111)**

After the block ending at line 110 (`pub static AGENT_SERVICE_RUNNING: ... = AtomicBool::new(false);`), add:

```rust
/// Set to `true` when `AgentService.createHiddenWebView()` cannot proceed because
/// SYSTEM_ALERT_WINDOW is not granted. App.tsx reads this via `get_agent_service_status`
/// to fall back immediately instead of waiting the full 15-second timeout.
/// Reset to `false` in `notifyServiceStarted` so each new service start is fresh.
pub static AGENT_OVERLAY_PERMISSION_DENIED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
```

- [ ] **Step 2: Add the JNI export after notifyServiceStopped (around line 300)**

After the `Java_app_pidroid_AgentService_notifyServiceStopped` function (which ends around line 300), add:

```rust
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
```

- [ ] **Step 3: Reset the atomic in notifyServiceStarted**

Inside `Java_app_pidroid_AgentService_notifyServiceStarted` (around line 256, right after `AGENT_SERVICE_RUNNING.store(true, ...)`), add:

```rust
    // Reset permission-denied flag so a re-launch after granting the permission works.
    AGENT_OVERLAY_PERMISSION_DENIED.store(false, std::sync::atomic::Ordering::Release);
```

- [ ] **Step 4: Verify the Rust crate compiles**

```bash
cd src-tauri && cargo check
```

Expected: no errors.

---

### Task 2: Update service_lifecycle.rs — new status field, reset on stop, open_overlay_settings command

**Files:**
- Modify: `src-tauri/src/service_lifecycle.rs`

- [ ] **Step 1: Import the new atomic**

The current import at line 45 reads:

```rust
use crate::service_ipc::{AGENT_SEND_QUEUE, AGENT_SERVICE_RUNNING, AGENT_WORKER_READY};
```

Replace with:

```rust
use crate::service_ipc::{AGENT_OVERLAY_PERMISSION_DENIED, AGENT_SEND_QUEUE, AGENT_SERVICE_RUNNING, AGENT_WORKER_READY};
```

- [ ] **Step 2: Add the new field to AgentServiceStatus**

The struct (around line 49) currently reads:

```rust
pub struct AgentServiceStatus {
    pub running: bool,
    pub agent_ready: bool,
}
```

Replace with:

```rust
pub struct AgentServiceStatus {
    pub running: bool,
    pub agent_ready: bool,
    /// True when the service is running but the hidden WebView could not be created
    /// because SYSTEM_ALERT_WINDOW is not granted. App.tsx uses this to fall back
    /// immediately and show the permission dialog.
    pub overlay_permission_denied: bool,
}
```

- [ ] **Step 3: Read the new atomic in get_agent_service_status**

The Android branch (around line 69) currently reads:

```rust
    #[cfg(target_os = "android")]
    {
        let running = AGENT_SERVICE_RUNNING.load(std::sync::atomic::Ordering::Acquire);
        let agent_ready =
            running && AGENT_WORKER_READY.load(std::sync::atomic::Ordering::Acquire);
        Ok(AgentServiceStatus { running, agent_ready })
    }
```

Replace with:

```rust
    #[cfg(target_os = "android")]
    {
        let running = AGENT_SERVICE_RUNNING.load(std::sync::atomic::Ordering::Acquire);
        let agent_ready =
            running && AGENT_WORKER_READY.load(std::sync::atomic::Ordering::Acquire);
        let overlay_permission_denied =
            running && AGENT_OVERLAY_PERMISSION_DENIED.load(std::sync::atomic::Ordering::Acquire);
        Ok(AgentServiceStatus { running, agent_ready, overlay_permission_denied })
    }
```

Also update the non-Android branch (around line 76):

```rust
    #[cfg(not(target_os = "android"))]
    {
        Ok(AgentServiceStatus { running: false, agent_ready: false, overlay_permission_denied: false })
    }
```

- [ ] **Step 4: Reset the atomic in stop_agent_service**

The `stop_agent_service` function currently reads:

```rust
pub fn stop_agent_service(_app: AppHandle) -> Result<(), String> {
    AGENT_WORKER_READY.store(false, std::sync::atomic::Ordering::Release);
    AGENT_SERVICE_RUNNING.store(false, std::sync::atomic::Ordering::Release);
```

Add the reset after those two lines:

```rust
pub fn stop_agent_service(_app: AppHandle) -> Result<(), String> {
    AGENT_WORKER_READY.store(false, std::sync::atomic::Ordering::Release);
    AGENT_SERVICE_RUNNING.store(false, std::sync::atomic::Ordering::Release);
    AGENT_OVERLAY_PERMISSION_DENIED.store(false, std::sync::atomic::Ordering::Release);
```

- [ ] **Step 5: Add the open_overlay_settings command at the end of the file**

Append to the end of `src-tauri/src/service_lifecycle.rs`:

```rust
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
```

- [ ] **Step 6: Verify the Rust crate compiles**

```bash
cd src-tauri && cargo check
```

Expected: no errors.

---

### Task 3: Register open_overlay_settings in lib.rs

**Files:**
- Modify: `src-tauri/src/lib.rs:95-101`

- [ ] **Step 1: Add the new command to the invoke_handler**

In `src/lib.rs`, the `service_lifecycle` block in `tauri::generate_handler!` currently reads (around lines 95-101):

```rust
            // service_lifecycle (Phase 6 Task 5d / 5e)
            service_lifecycle::get_agent_service_status,
            service_lifecycle::start_agent_service,
            service_lifecycle::stop_agent_service,
            service_lifecycle::agent_send,
            service_lifecycle::agent_recv,
            service_lifecycle::update_agent_notification,
```

Replace with:

```rust
            // service_lifecycle (Phase 6 Task 5d / 5e)
            service_lifecycle::get_agent_service_status,
            service_lifecycle::start_agent_service,
            service_lifecycle::stop_agent_service,
            service_lifecycle::open_overlay_settings,
            service_lifecycle::agent_send,
            service_lifecycle::agent_recv,
            service_lifecycle::update_agent_notification,
```

- [ ] **Step 2: Verify the Rust crate compiles**

```bash
cd src-tauri && cargo check
```

Expected: no errors.

---

### Task 4: Update AgentService.kt to call notifyOverlayPermissionDenied

**Files:**
- Modify: `src-tauri/android/app/src/main/java/app/pidroid/AgentService.kt`

- [ ] **Step 1: Declare the external JNI function**

AgentService.kt already has these declarations around line 176-235:

```kotlin
    private external fun getServiceInvokeKey(): String
    // ...
    private external fun notifyServiceStarted()
    private external fun notifyServiceStopped()
    private external fun pollAgentSendMessages(): String
    // ...
    private external fun serviceInvoke(callId: String, cmd: String, payloadJson: String)
```

Add the new declaration after `notifyServiceStopped`:

```kotlin
    private external fun notifyOverlayPermissionDenied()
```

- [ ] **Step 2: Call it in createHiddenWebView when permission is missing**

In `createHiddenWebView()` (around line 427), the current permission check is:

```kotlin
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            if (!android.provider.Settings.canDrawOverlays(this)) {
                Log.w(
                    TAG,
                    "SYSTEM_ALERT_WINDOW not granted — cannot create hidden WebView. " +
                    "Agent worker will not run in the background. " +
                    "Grant via: Settings → Apps → PiDroid → Display over other apps, " +
                    "or via adb: adb shell appops set app.pidroid SYSTEM_ALERT_WINDOW allow",
                )
                return
            }
        }
```

Replace with:

```kotlin
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            if (!android.provider.Settings.canDrawOverlays(this)) {
                Log.w(
                    TAG,
                    "SYSTEM_ALERT_WINDOW not granted — cannot create hidden WebView. " +
                    "Agent worker will not run in the background. " +
                    "Grant via: Settings → Apps → PiDroid → Display over other apps, " +
                    "or via adb: adb shell appops set app.pidroid SYSTEM_ALERT_WINDOW allow",
                )
                notifyOverlayPermissionDenied()
                return
            }
        }
```

- [ ] **Step 3: No Kotlin build step needed here** — the APK build in Task 7 compiles Kotlin.

---

### Task 5: Add openOverlaySettings to MainWebViewHolder.kt

**Files:**
- Modify: `src-tauri/android/app/src/main/java/app/pidroid/MainWebViewHolder.kt`

- [ ] **Step 1: Add required import**

At the top of `MainWebViewHolder.kt`, the existing imports are:

```kotlin
import android.content.Context
import android.content.Intent
import android.os.Build
import android.util.Log
```

Add:

```kotlin
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.Settings
import android.util.Log
```

- [ ] **Step 2: Add the openOverlaySettings static method**

At the end of the `object MainWebViewHolder` body, after `stopAgentService()` (around line 124), add:

```kotlin
    /**
     * Open the Android "Display over other apps" settings page for PiDroid.
     *
     * Called by Rust `open_overlay_settings` Tauri command via JNI. Fires the
     * `Settings.ACTION_MANAGE_OVERLAY_PERMISSION` intent targeted at this package,
     * taking the user directly to the toggle without navigating through App Info.
     *
     * FLAG_ACTIVITY_NEW_TASK is required when starting an activity from a non-activity
     * context (applicationContext is not an Activity).
     */
    @JvmStatic
    fun openOverlaySettings() {
        val ctx = appContext ?: run {
            Log.e(TAG, "[pidroid:lifecycle] openOverlaySettings: appContext not set")
            return
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            val intent = Intent(
                Settings.ACTION_MANAGE_OVERLAY_PERMISSION,
                Uri.parse("package:${ctx.packageName}"),
            ).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            ctx.startActivity(intent)
            Log.i(TAG, "[pidroid:lifecycle] openOverlaySettings: launched settings intent")
        }
    }
```

---

### Task 6: Update TypeScript types and add openOverlaySettings helper

**Files:**
- Modify: `src/lib/service-transport.ts`

- [ ] **Step 1: Add overlay_permission_denied to AgentServiceStatus**

The interface (around line 102) currently reads:

```ts
export interface AgentServiceStatus {
  running: boolean;
  agent_ready: boolean;
}
```

Replace with:

```ts
export interface AgentServiceStatus {
  running: boolean;
  agent_ready: boolean;
  /** True when the service is running but SYSTEM_ALERT_WINDOW was not granted. */
  overlay_permission_denied: boolean;
}
```

- [ ] **Step 2: Add openOverlaySettings export at the end of the file**

Append to `src/lib/service-transport.ts`:

```ts
/**
 * Open the Android overlay permission settings page for PiDroid.
 * Calls the `open_overlay_settings` Tauri command, which fires
 * Settings.ACTION_MANAGE_OVERLAY_PERMISSION via a Kotlin Intent.
 * On non-Android this is a no-op.
 */
export async function openOverlaySettings(): Promise<void> {
  return invoke<void>("open_overlay_settings");
}
```

- [ ] **Step 3: Verify build**

```bash
npm run build
```

Expected: TypeScript errors in App.tsx about missing `overlay_permission_denied` in the fallback status object — confirms the type propagated. Fix those in Task 7.

---

### Task 7: Update App.tsx — instant fallback, permission state, banner UI

**Files:**
- Modify: `src/App.tsx`

- [ ] **Step 1: Import openOverlaySettings**

The existing import from `./lib/service-transport` (around line 22) reads:

```ts
import {
  createServicePort,
  getAgentServiceStatus,
  startAgentService,
  updateAgentNotification,
  type AgentServiceStatus,
  type ServiceRpcPort,
} from "./lib/service-transport";
```

Replace with:

```ts
import {
  createServicePort,
  getAgentServiceStatus,
  openOverlaySettings,
  startAgentService,
  updateAgentNotification,
  type AgentServiceStatus,
  type ServiceRpcPort,
} from "./lib/service-transport";
```

- [ ] **Step 2: Update waitForAgentReady to return early on permission denial**

The `waitForAgentReady` function (lines 36-47) currently reads:

```ts
async function waitForAgentReady(timeoutMs = 15_000, pollMs = 300): Promise<AgentServiceStatus> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const status = await getAgentServiceStatus();
    if (status.agent_ready) return status;
    await new Promise((r) => setTimeout(r, pollMs));
  }
  throw new Error(
    "[pidroid] Timed out waiting for AgentService worker to become ready " +
    `(${timeoutMs}ms). Check logcat for '[pidroid] agent worker started'.`,
  );
}
```

Replace with:

```ts
async function waitForAgentReady(timeoutMs = 15_000, pollMs = 300): Promise<AgentServiceStatus> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const status = await getAgentServiceStatus();
    if (status.agent_ready) return status;
    // Permission not granted — return immediately so the caller can show the dialog
    // rather than waiting for the full timeout.
    if (status.overlay_permission_denied) return status;
    await new Promise((r) => setTimeout(r, pollMs));
  }
  throw new Error(
    "[pidroid] Timed out waiting for AgentService worker to become ready " +
    `(${timeoutMs}ms). Check logcat for '[pidroid] agent worker started'.`,
  );
}
```

- [ ] **Step 3: Add overlayPermissionDenied state**

In the App component, after the `servicePortRef` declaration (around line 65), add:

```ts
  const [overlayPermissionDenied, setOverlayPermissionDenied] = useState(false);
```

- [ ] **Step 4: Fix the fallback status default and handle denial in the boot path**

In the `catch` block for `get_agent_service_status` (around line 148-151), update the fallback:

```ts
        status = { running: false, agent_ready: false, overlay_permission_denied: false };
```

Then, after `readyStatus = await waitForAgentReady();` resolves (around line 167), check for the denial:

The current code inside the try block reads:

```ts
          } else {
            // Service just started or is still booting — poll for readiness.
            console.log("[pidroid] waiting for agent worker to become ready…");
            readyStatus = await waitForAgentReady();
          }
```

Replace with:

```ts
          } else {
            // Service just started or is still booting — poll for readiness.
            console.log("[pidroid] waiting for agent worker to become ready…");
            readyStatus = await waitForAgentReady();
            if (readyStatus.overlay_permission_denied) {
              // Permission not granted — fall through to in-process worker and show dialog.
              console.warn("[pidroid] AgentService WebView not created: SYSTEM_ALERT_WINDOW not granted");
              setOverlayPermissionDenied(true);
              readyStatus = undefined;
            }
          }
```

- [ ] **Step 5: Add the handleGrantOverlayPermission callback**

After the `onSetEditorText` callback (around line 112), add:

```ts
  const handleGrantOverlayPermission = useCallback(async () => {
    try {
      await openOverlaySettings();
    } catch (err) {
      console.error("[pidroid] open_overlay_settings failed:", err);
    }
  }, []);
```

- [ ] **Step 6: Add the permission banner to the render**

In the `return (...)` block, after `<CredentialFailureBanner client={client} />` (line 542), add:

```tsx
        {overlayPermissionDenied && (
          <div style={{ padding: "8px 16px", background: "#2a1a0e", color: "#ffb347", display: "flex", alignItems: "center", gap: "12px", fontSize: "13px", flexShrink: 0 }}>
            <span style={{ flex: 1 }}>Background agent disabled — grant overlay permission for background persistence.</span>
            <button
              style={{ padding: "4px 12px", background: "#e67e22", color: "white", border: "none", borderRadius: "4px", cursor: "pointer", flexShrink: 0 }}
              onClick={handleGrantOverlayPermission}
            >
              Grant
            </button>
          </div>
        )}
```

- [ ] **Step 7: Verify build passes**

```bash
npm run build
```

Expected: exits 0 with no TypeScript errors.

- [ ] **Step 8: Run unit tests**

```bash
npm test
```

Expected: all tests pass.

---

### Task 8: Build APK, install, and verify on Android

**Files:** None (verification only)

- [ ] **Step 1: Build the test APK**

```bash
npm run test:android:build
```

Expected: APK built successfully.

- [ ] **Step 2: Install on the emulator**

```bash
npm run test:android:install
```

Expected: `Success`.

- [ ] **Step 3: Revoke SYSTEM_ALERT_WINDOW and run a cold boot to verify instant fallback**

```bash
# Revoke permission and clear app data
$HOME/Android/Sdk/platform-tools/adb shell pm clear app.pidroid
# Clear logcat
$HOME/Android/Sdk/platform-tools/adb logcat -c
# Start the app
$HOME/Android/Sdk/platform-tools/adb shell am start -n app.pidroid/app.pidroid.MainActivity
# Wait 4 seconds (much less than the old 15-second timeout)
sleep 4
# Check logcat — should see the denial logged and in-process worker starting, NOT the 15s timeout
$HOME/Android/Sdk/platform-tools/adb logcat -d | grep -E "(SYSTEM_ALERT|overlay|AgentService.*boot failed|agent worker started|waiting for agent)" | head -20
```

Expected: See `notifyOverlayPermissionDenied` or the `SYSTEM_ALERT_WINDOW not granted` warning, followed by `agent worker started` — all within ~2 seconds, not 15 seconds. Should NOT see `Timed out waiting for AgentService`.

- [ ] **Step 4: Run the Android bash test suite**

```bash
npm run test:android:bash
```

Expected: all tests pass.

- [ ] **Step 5: Verify permission dialog appears (manual)**

With the emulator running and permission NOT granted, open the app. The orange banner "Background agent disabled — grant overlay permission for background persistence." should appear below the tab bar. Tapping "Grant" should open the Android overlay permission settings page for PiDroid.

- [ ] **Step 6: Commit**

```bash
git add \
  src-tauri/src/service_ipc.rs \
  src-tauri/src/service_lifecycle.rs \
  src-tauri/src/lib.rs \
  src-tauri/android/app/src/main/java/app/pidroid/AgentService.kt \
  src-tauri/android/app/src/main/java/app/pidroid/MainWebViewHolder.kt \
  src/lib/service-transport.ts \
  src/App.tsx
git commit -m "feat(android): instant SYSTEM_ALERT_WINDOW detection + permission dialog"
```
