/// share_text — invoke the Android share sheet for session JSONL.
///
/// ## Why Android share sheet (not a curl endpoint)?
///
/// The curl+endpoint approach required users to configure a custom server
/// before a session could be shared. Android's ACTION_SEND intent opens the
/// system chooser — Save to Files, Gmail, Drive, Telegram, Copy, etc. —
/// without any user setup. The result is the same session JSONL content,
/// but delivered through the platform's native sharing mechanism.
///
/// ## Non-Android platforms
///
/// Desktop and iOS don't have a direct equivalent to Android's ACTION_SEND
/// chooser. The command returns an error on non-Android platforms so the
/// caller (the `export_session_jsonl` RPC handler) can fall back to writing
/// the file under app_data_dir/exports/ rather than silently doing nothing.
///
/// ## Size limit
///
/// A 5 MB cap prevents Android's Binder transaction buffer (1 MB by default,
/// extendable to ~8 MB) from being hit. Session JSONL files are typically a
/// few KB; 5 MB is a hard upper bound for safety.

const MAX_TEXT_BYTES: usize = 5 * 1024 * 1024; // 5 MB

/// Share `text` via the platform's native share sheet.
///
/// On Android: fires `Intent.ACTION_SEND` with `text/plain` MIME type,
/// opening the system chooser so the user can pick Gmail, Drive, Telegram, etc.
///
/// On non-Android: returns `Err("share_text not available on this platform")`.
#[tauri::command]
pub async fn share_text(text: String) -> Result<(), String> {
    if text.is_empty() {
        return Err("share_text: text must not be empty".to_string());
    }
    if text.len() > MAX_TEXT_BYTES {
        return Err(format!(
            "share_text: text is too large ({} bytes; maximum is {} bytes)",
            text.len(),
            MAX_TEXT_BYTES
        ));
    }

    share_text_impl(text)
}

// ---------------------------------------------------------------------------
// Platform dispatch
// ---------------------------------------------------------------------------

#[cfg(target_os = "android")]
fn share_text_impl(text: String) -> Result<(), String> {
    jni_share_text(text)
}

#[cfg(not(target_os = "android"))]
fn share_text_impl(_text: String) -> Result<(), String> {
    Err("share_text not available on this platform".to_string())
}

// ---------------------------------------------------------------------------
// Android JNI helper
// ---------------------------------------------------------------------------

/// Call `MainActivity.shareText(text)` via JNI to open the Android share sheet.
///
/// Uses the JVM stored in `JVM_STORE` (captured from AgentService's first
/// `getServiceInvokeKey` call). If the JVM is not yet initialised, returns an
/// error — the app is still booting and the share action cannot be performed.
///
/// The Kotlin method runs `startActivity(Intent.createChooser(...))` on the
/// UI thread via `runOnUiThread`, so it is safe to call from any thread.
#[cfg(target_os = "android")]
fn jni_share_text(text: String) -> Result<(), String> {
    use crate::service_ipc::JVM_STORE;

    let vm_ptr = {
        let guard = JVM_STORE.lock().unwrap_or_else(|e| e.into_inner());
        match guard.as_ref() {
            Some(jvmptr) => jvmptr.0,
            None => return Err(
                "share_text: JVM not yet initialised. \
                 AgentService must call getServiceInvokeKey() before share_text."
                    .to_string()
            ),
        }
    };

    // SAFETY: vm_ptr is captured from a valid JNI call and lives for the
    // process lifetime (Android JVM is a process singleton).
    let vm = unsafe { jni::JavaVM::from_raw(vm_ptr) }.map_err(|e| e.to_string())?;
    let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;

    let cls = env
        .find_class("app/pidroid/MainActivity")
        .map_err(|e| format!("share_text: find_class MainActivity failed: {e}"))?;
    let j_text = env
        .new_string(&text)
        .map_err(|e| format!("share_text: new_string failed: {e}"))?;
    env.call_static_method(
        cls,
        "shareText",
        "(Ljava/lang/String;)V",
        &[jni::objects::JValue::Object(j_text.as_ref())],
    )
    .map_err(|e| format!("share_text: shareText JNI call failed: {e}"))?;
    Ok(())
}
