//! Shared JNI helpers for the Android build.
//!
//! Two Android/ART hazards live here, both of which have already cost us a hard
//! crash. Any code that attaches to the JVM should go through this module rather
//! than calling `find_class` / `attach_current_thread` directly.
//!
//! ## 1. `FindClass` cannot see app classes on every thread
//!
//! `FindClass` resolves against the class loader of the Java frame below the
//! native call. A thread attached with `AttachCurrentThread` — every Tokio
//! worker thread that Tauri dispatches `async` commands onto — has no Java
//! frames at all, so the lookup falls back to the *system* class loader, which
//! only knows framework classes. `find_class("app/pidroid/…")` therefore fails
//! there while succeeding from sync commands, which run on the Android IPC/UI
//! thread. [`find_app_class`] resolves through the app class loader instead, so
//! it works from any thread.
//!
//! ## 2. A pending Java exception kills the process on detach
//!
//! jni-rs surfaces a failed JNI call as `Err(Error::JavaException)` but leaves
//! the throwable *pending* on the thread (`check_exception!` never clears it).
//! When the `AttachGuard` drops, `DetachCurrentThread` runs with the exception
//! still pending, and ART hands it to the default uncaught-exception handler,
//! `RuntimeInit$KillApplicationHandler`, which calls `Process.killProcess()`.
//!
//! That turned a recoverable "class not found" into the app vanishing to the
//! home screen on every "Export JSONL" tap. [`with_jvm`] clears any pending
//! exception before its guard drops, so a JNI failure stays an `Err` the caller
//! can fall back from.

use jni::objects::{JClass, JObject, JValue};

/// Clear a pending Java exception, describing it to logcat first.
///
/// `exception_describe` writes the throwable and its stack trace to logcat, so
/// swallowing the exception here still leaves the failure diagnosable.
pub fn clear_pending_exception(env: &jni::JNIEnv<'_>) {
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_describe();
        let _ = env.exception_clear();
    }
}

/// Run `f` with a `JNIEnv` attached to the current thread.
///
/// Uses the `JavaVM` captured in `service_ipc::JVM_STORE` (set by the first
/// `AgentService` JNI entry point). Returns `Err` if the JVM has not been
/// captured yet — the app is still booting.
///
/// Guarantees no pending Java exception survives the call, which is what keeps
/// a JNI failure from killing the process when the thread detaches.
pub fn with_jvm<F, T>(f: F) -> Result<T, String>
where
    F: FnOnce(&mut jni::JNIEnv<'_>) -> Result<T, String>,
{
    let vm_ptr = {
        let guard = crate::service_ipc::JVM_STORE
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        match guard.as_ref() {
            Some(jvmptr) => jvmptr.0,
            None => {
                return Err(
                    "[pidroid] JNI: JVM not yet initialised. AgentService must call \
                     getServiceInvokeKey() before any JNI call."
                        .to_string(),
                )
            }
        }
    };

    // SAFETY: vm_ptr is captured from a valid JNI call and lives for the
    // process lifetime (the Android JVM is a process singleton).
    let vm = unsafe { jni::JavaVM::from_raw(vm_ptr) }.map_err(|e| e.to_string())?;
    let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;

    // CRITICAL: the clear must run before the AttachGuard drops (i.e. before
    // DetachCurrentThread) on EVERY exit path, including an unwind. A panic
    // inside `f` would otherwise unwind past the guard with a throwable still
    // pending and put the process kill right back — so catch it, clear, and
    // resume. (A Drop guard would be the tidier idiom, but it would have to hold
    // a borrow of `env` that conflicts with the `&mut` handed to `f`, or a raw
    // JNIEnv pointer; this keeps the invariant without unsafe.)
    //
    // Caveat: under `panic = "abort"` catch_unwind never runs and the process
    // aborts before the clear. No profile sets that today; if one ever does, the
    // abort supersedes the crash this guards against anyway.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&mut env)));

    clear_pending_exception(&env);

    match result {
        Ok(r) => r,
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

/// Resolve an app class by binary name (`app.pidroid.MainActivity`) from a
/// thread that may have no Java frames.
///
/// Primary path: take the app class loader from the `AGENT_SERVICE_CLASS` global
/// ref — cached on the Android main thread, valid on any thread — and call
/// `ClassLoader.loadClass`. `java.lang.Class` and `java.lang.ClassLoader` are
/// boot-classpath types, so those method lookups work everywhere.
///
/// Fallback: plain `find_class`, which succeeds only when the calling thread has
/// app Java frames on its stack (sync Tauri commands do).
pub fn find_app_class<'local>(
    env: &mut jni::JNIEnv<'local>,
    binary_name: &str,
) -> Result<JClass<'local>, String> {
    let cached_cls = {
        let guard = crate::service_ipc::AGENT_SERVICE_CLASS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.as_ref().map(|r| r.0)
    };

    if let Some(cls_raw) = cached_cls {
        // SAFETY: cls_raw is a JNI global reference that lives for the process
        // lifetime and is valid on any thread.
        let anchor = unsafe { JObject::from_raw(cls_raw) };
        match load_class_via_loader(env, &anchor, binary_name) {
            Ok(obj) => return Ok(JClass::from(obj)),
            Err(e) => {
                // Clear before falling back: the next JNI call must not run with
                // this exception pending.
                clear_pending_exception(env);
                eprintln!(
                    "[pidroid] JNI: app-class-loader lookup of {binary_name} failed \
                     ({e}); falling back to find_class"
                );
            }
        }
    }

    let jni_name = binary_name.replace('.', "/");
    match env.find_class(&jni_name) {
        Ok(cls) => Ok(cls),
        Err(e) => {
            clear_pending_exception(env);
            Err(format!("[pidroid] JNI: could not resolve {binary_name}: {e}"))
        }
    }
}

/// `anchor.getClassLoader().loadClass(binary_name)`.
///
/// `anchor` is any app class object; its loader is the app class loader, which
/// resolves app classes regardless of which thread we are on.
fn load_class_via_loader<'local>(
    env: &mut jni::JNIEnv<'local>,
    anchor: &JObject<'_>,
    binary_name: &str,
) -> Result<JObject<'local>, String> {
    let loader = env
        .call_method(anchor, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])
        .map_err(|e| format!("getClassLoader failed: {e}"))?
        .l()
        .map_err(|e| format!("getClassLoader returned a non-object: {e}"))?;

    let name = env
        .new_string(binary_name)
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
