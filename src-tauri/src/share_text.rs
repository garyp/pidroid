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
/// The JSONL travels as an `Intent` extra, and intent extras are marshalled
/// through Android's Binder transaction buffer — **1 MB shared per process**,
/// not per transaction. Exceeding it makes `startActivity` throw
/// `TransactionTooLargeException` on the UI thread, which kills the app.
///
/// The cap was previously 5 MB, i.e. five times above the limit it was
/// documented to protect against, so it could never fire. 256 KB leaves ample
/// headroom for other in-flight transactions. Anything larger falls back to the
/// `fs_copy_in` path in the `export_session_jsonl` RPC handler.

const MAX_TEXT_BYTES: usize = 256 * 1024; // 256 KB

/// Reject payloads that cannot safely cross an Android Binder transaction.
///
/// Split out from the command body so it can be unit-tested without a JVM.
fn validate_text(text: &str) -> Result<(), String> {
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
    Ok(())
}

/// Share `text` via the platform's native share sheet.
///
/// On Android: fires `Intent.ACTION_SEND` with `text/plain` MIME type,
/// opening the system chooser so the user can pick Gmail, Drive, Telegram, etc.
///
/// On non-Android: returns `Err("share_text not available on this platform")`.
#[tauri::command]
pub async fn share_text(text: String) -> Result<(), String> {
    validate_text(&text)?;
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
///
/// ## Why this function is careful about class lookup and pending exceptions
///
/// `share_text` is the only `#[tauri::command]` here declared `async`, so Tauri
/// dispatches it onto the async runtime. A Tokio worker thread has no Java stack
/// frames, so `FindClass` resolves against the *system* class loader, which does
/// not know app classes — `find_class("app/pidroid/MainActivity")` fails there.
/// That is the same constraint `jni_update_notification` works around with the
/// pre-cached `AGENT_SERVICE_CLASS` global ref (see `service_ipc.rs`).
///
/// The failure was not graceful: jni-rs reports a failed call as
/// `Err(Error::JavaException)` but leaves the `ClassNotFoundException` *pending*
/// on the thread. When the `AttachGuard` then dropped, `DetachCurrentThread` ran
/// with an exception still pending, so ART handed it to the default uncaught
/// handler (`RuntimeInit$KillApplicationHandler`), which kills the process — the
/// app vanished to the home screen with "the app keeps crashing" on every
/// "Export JSONL", at any session size.
///
/// So this function does two things:
/// 1. Resolves `MainActivity` through the app class loader (reachable from any
///    thread) instead of `FindClass`, with `find_class` kept only as a fallback.
/// 2. Clears any pending Java exception before returning, on every path. That
///    invariant is what keeps a JNI failure an `Err` instead of a process kill.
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

    let result = jni_share_text_inner(&mut env, &text);

    // CRITICAL: never let a pending Java exception outlive this function.
    //
    // The AttachGuard detaches the thread when it drops a few lines below, and
    // ART treats "detach with pending exception" as an uncaught exception, which
    // kills the app process. Clearing here is what turns every JNI failure above
    // into a plain `Err` that the caller can fall back from.
    clear_pending_exception(&env);

    result
}

/// Clear a pending Java exception, logging it to logcat first.
///
/// `exception_describe` writes the throwable and its stack to logcat so a
/// failure is still diagnosable after we swallow it.
#[cfg(target_os = "android")]
fn clear_pending_exception(env: &jni::JNIEnv<'_>) {
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_describe();
        let _ = env.exception_clear();
    }
}

/// The JNI body of `jni_share_text`, split out so its caller can guarantee the
/// pending-exception cleanup runs on every return path.
#[cfg(target_os = "android")]
fn jni_share_text_inner(env: &mut jni::JNIEnv<'_>, text: &str) -> Result<(), String> {
    let cls = resolve_main_activity_class(env)?;
    let j_text = env
        .new_string(text)
        .map_err(|e| format!("share_text: new_string failed: {e}"))?;
    env.call_static_method(
        &cls,
        "shareText",
        "(Ljava/lang/String;)V",
        &[jni::objects::JValue::Object(j_text.as_ref())],
    )
    .map_err(|e| format!("share_text: shareText JNI call failed: {e}"))?;
    Ok(())
}

/// Resolve `app.pidroid.MainActivity` from a thread that may have no Java frames.
///
/// Primary path: take the app class loader from the cached `AGENT_SERVICE_CLASS`
/// global ref (cached on the Android main thread, valid on any thread) and call
/// `ClassLoader.loadClass`. `java.lang.Class` and `java.lang.ClassLoader` are
/// boot-classpath types, so the method lookups themselves work everywhere.
///
/// Fallback: plain `find_class`, which succeeds only when the calling thread has
/// app Java frames on its stack. A failure here leaves a pending exception, so
/// it is cleared before returning the error to keep the "no pending exception
/// escapes" invariant local to this function too.
#[cfg(target_os = "android")]
fn resolve_main_activity_class<'local>(
    env: &mut jni::JNIEnv<'local>,
) -> Result<jni::objects::JClass<'local>, String> {
    use crate::service_ipc::AGENT_SERVICE_CLASS;
    use jni::objects::{JClass, JObject};

    let cached_cls = {
        let guard = AGENT_SERVICE_CLASS.lock().unwrap_or_else(|e| e.into_inner());
        guard.as_ref().map(|r| r.0)
    };

    if let Some(cls_raw) = cached_cls {
        // SAFETY: cls_raw is a JNI global reference that lives for the process
        // lifetime and is valid on any thread.
        let anchor = unsafe { JObject::from_raw(cls_raw) };
        match load_main_activity_via_loader(env, &anchor) {
            Ok(obj) => return Ok(JClass::from(obj)),
            Err(e) => {
                // Clear before falling back: the next JNI call must not run with
                // this exception pending.
                clear_pending_exception(env);
                eprintln!(
                    "[pidroid] share_text: app-class-loader lookup of MainActivity \
                     failed ({e}); falling back to find_class"
                );
            }
        }
    }

    match env.find_class("app/pidroid/MainActivity") {
        Ok(cls) => Ok(cls),
        Err(e) => {
            clear_pending_exception(env);
            Err(format!("share_text: could not resolve MainActivity: {e}"))
        }
    }
}

/// `anchor.getClassLoader().loadClass("app.pidroid.MainActivity")`.
///
/// `anchor` is any app class object; its loader is the app class loader, which
/// resolves app classes regardless of which thread we are on.
#[cfg(target_os = "android")]
fn load_main_activity_via_loader<'local>(
    env: &mut jni::JNIEnv<'local>,
    anchor: &jni::objects::JObject<'_>,
) -> Result<jni::objects::JObject<'local>, String> {
    use jni::objects::JValue;

    let loader = env
        .call_method(anchor, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])
        .map_err(|e| format!("getClassLoader failed: {e}"))?
        .l()
        .map_err(|e| format!("getClassLoader returned a non-object: {e}"))?;

    let name = env
        .new_string("app.pidroid.MainActivity")
        .map_err(|e| format!("new_string failed: {e}"))?;

    env.call_method(
        &loader,
        "loadClass",
        "(Ljava/lang/String;)Ljava/lang/Class;",
        &[JValue::Object(name.as_ref())],
    )
    .map_err(|e| format!("loadClass failed: {e}"))?
    .l()
    .map_err(|e| format!("loadClass returned a non-object: {e}"))
}

#[cfg(test)]
mod tests {
    use super::{validate_text, MAX_TEXT_BYTES};

    #[test]
    fn empty_text_rejected() {
        assert!(validate_text("").is_err());
    }

    #[test]
    fn ordinary_session_accepted() {
        assert!(validate_text("{\"type\":\"message\"}\n").is_ok());
    }

    // The cap exists to keep the payload inside Android's 1 MB per-process
    // Binder transaction buffer; over it, startActivity throws
    // TransactionTooLargeException on the UI thread and kills the app. It was
    // previously 5 MB, so it sat above the limit it was meant to enforce and
    // could never fire.
    #[test]
    fn cap_stays_below_the_binder_transaction_limit() {
        assert!(
            MAX_TEXT_BYTES < 1024 * 1024,
            "MAX_TEXT_BYTES ({MAX_TEXT_BYTES}) must stay under Android's 1 MB Binder buffer"
        );
    }

    #[test]
    fn text_at_the_cap_accepted_and_over_it_rejected() {
        let at_cap = "a".repeat(MAX_TEXT_BYTES);
        assert!(validate_text(&at_cap).is_ok());

        let over_cap = "a".repeat(MAX_TEXT_BYTES + 1);
        let err = validate_text(&over_cap).expect_err("oversize text must be rejected");
        assert!(err.contains("too large"), "unexpected error: {err}");
    }
}
