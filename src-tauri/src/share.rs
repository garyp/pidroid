//! share_file — hand a file to the platform's native share sheet.
//!
//! ## Why Android share sheet (not a curl endpoint)?
//!
//! The curl+endpoint approach required users to configure a custom server
//! before a session could be shared. Android's ACTION_SEND intent opens the
//! system chooser — Save to Files, Gmail, Drive, Telegram, etc. — without any
//! user setup.
//!
//! ## Why a content:// URI and not the text
//!
//! This started life as `share_text`, which put the whole session JSONL into
//! `Intent.EXTRA_TEXT`. Intent extras are marshalled through Android's Binder
//! transaction buffer — 1 MB *shared per process* — so a large session made
//! `startActivity` throw `TransactionTooLargeException` on the UI thread and
//! killed the app. (The guard meant to prevent that was set to 5 MB, five times
//! above the limit it was documented to enforce, so it could never fire.)
//!
//! Sharing the file as a `FileProvider` `content://` URI puts only the URI in
//! the intent, so:
//!   - export works at any session size, with no cap to tune, and
//!   - the recipient gets a `.jsonl` attachment rather than a wall of pasted
//!     text.
//!
//! The provider is declared in `AndroidManifest.xml` with `exported="false"`;
//! read access is granted per-URI, for one share, via
//! `FLAG_GRANT_READ_URI_PERMISSION`. Its single root is the cache exports dir
//! (`src-tauri/android/app/src/main/res/xml/file_paths.xml`), which is why
//! exports live there rather than in the fs-bridge sandbox — see the
//! `exports` module docs.
//!
//! ## Non-Android platforms
//!
//! Desktop and iOS don't have a direct equivalent to Android's ACTION_SEND
//! chooser. The command returns an error there so the caller (the
//! `export_session_jsonl` RPC handler) can report the on-disk path under
//! `app_data_dir/workspace/exports/` instead.

use tauri::AppHandle;

/// Default MIME type for shared files.
///
/// A concrete document type puts file-capable targets (Drive, Files, Gmail,
/// Keep) in the chooser. `text/plain` would widen the list but invites targets
/// that only read `EXTRA_TEXT` — which is empty here, since the payload is the
/// stream. Callers can override it per share.
const DEFAULT_MIME: &str = "application/json";

/// Share the file at sandbox-relative `path` via the platform's share sheet.
///
/// `path` must be an existing file inside the cache exports dir; anything else is
/// rejected. The share sheet is not a way to hand out arbitrary files.
///
/// On Android: fires `Intent.ACTION_SEND` with a `FileProvider` URI in
/// `EXTRA_STREAM`, opening the system chooser.
///
/// On non-Android: returns `Err("share_file not available on this platform")`,
/// which the caller reports as the on-disk path instead.
#[tauri::command]
pub async fn share_file(
    app: AppHandle,
    path: String,
    mime_type: Option<String>,
) -> Result<(), String> {
    // Containment is against the cache exports dir, which is also the only
    // directory the FileProvider is authorised over — so a path outside it
    // cannot be minted into a URI even if this check were removed.
    let target = crate::exports::resolve_in_exports(&app, &path)?;
    let absolute = target.to_string_lossy().into_owned();
    let mime = mime_type.unwrap_or_else(|| DEFAULT_MIME.to_string());
    share_file_impl(absolute, mime)
}

// ---------------------------------------------------------------------------
// Platform dispatch
// ---------------------------------------------------------------------------

/// Call `MainActivity.shareFile(path, mimeType)` via JNI.
///
/// Goes through `jni_util::with_jvm` + `find_app_class` rather than attaching
/// and calling `find_class` directly. `share_file` is `async`, so Tauri runs it
/// on the async runtime, where a bare `find_class` for an app class fails *and*
/// leaves a pending Java exception that kills the process on detach. See the
/// `jni_util` module docs — that crash is exactly what this command used to do
/// on every "Export JSONL" tap.
///
/// The Kotlin method hops to the UI thread itself via `runOnUiThread`, so this
/// is safe to call from any thread.
#[cfg(target_os = "android")]
fn share_file_impl(absolute_path: String, mime_type: String) -> Result<(), String> {
    crate::jni_util::with_jvm(|env| {
        let cls = crate::jni_util::find_app_class(env, "app.pidroid.MainActivity")?;
        let j_path = env
            .new_string(&absolute_path)
            .map_err(|e| format!("share_file: new_string(path) failed: {e}"))?;
        let j_mime = env
            .new_string(&mime_type)
            .map_err(|e| format!("share_file: new_string(mime) failed: {e}"))?;
        let dispatched = env
            .call_static_method(
                &cls,
                "shareFile",
                "(Ljava/lang/String;Ljava/lang/String;)Z",
                &[
                    jni::objects::JValue::Object(j_path.as_ref()),
                    jni::objects::JValue::Object(j_mime.as_ref()),
                ],
            )
            .map_err(|e| format!("share_file: shareFile JNI call failed: {e}"))?
            .z()
            .map_err(|e| format!("share_file: shareFile returned a non-boolean: {e}"))?;

        // Kotlin returns false when it could not even dispatch the chooser — no
        // live Activity, or the URI could not be minted. Surfacing that as an
        // error is what stops the caller reporting "shared" for a share sheet
        // the user never saw; it falls back to reporting the on-disk path.
        if !dispatched {
            return Err(
                "share_file: the share sheet could not be opened (no live Activity, \
                 or the file is outside every FileProvider root)"
                    .to_string(),
            );
        }
        Ok(())
    })
}

#[cfg(not(target_os = "android"))]
fn share_file_impl(_absolute_path: String, _mime_type: String) -> Result<(), String> {
    Err("share_file not available on this platform".to_string())
}
