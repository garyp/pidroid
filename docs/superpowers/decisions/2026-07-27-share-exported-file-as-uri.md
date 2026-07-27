# Share the exported session as a FileProvider URI, not as intent text

**Date:** 2026-07-27
**Status:** Accepted

## Context

"Export JSONL" in the session list killed the app: the user was dropped to the
home screen and Android reported "the app keeps crashing". It reproduced on a
two-message session, so it was not a size problem.

Two independent defects sat on that one path.

**1. The crash (any session size).** `share_text` was the only
`#[tauri::command]` that was both `async` and made a JNI call. Tauri dispatches
`async` commands onto the async runtime, and a Tokio worker thread has no Java
stack frames, so `FindClass` resolves against the *system* class loader, which
does not know app classes. `find_class("app/pidroid/MainActivity")` therefore
always failed there — the same constraint `service_ipc.rs` already documented and
worked around for `AgentService` with a pre-cached global class ref.

The failure was not graceful. jni-rs reports a failed call as
`Err(Error::JavaException)` but leaves the throwable *pending* on the thread
(`check_exception!` in jni-0.21.1 never clears it). When the `AttachGuard`
dropped, `DetachCurrentThread` ran with the `ClassNotFoundException` still
pending, and ART handed it to the default uncaught-exception handler,
`RuntimeInit$KillApplicationHandler`, which calls `Process.killProcess()`.

**2. A latent crash (large sessions).** `share_text` passed the entire session
JSONL as an `Intent.EXTRA_TEXT` extra. Intent extras are marshalled through
Android's Binder transaction buffer — 1 MB *shared per process* — so a large
session would have thrown `TransactionTooLargeException` on the UI thread, also
killing the app. The guard meant to prevent exactly this was set to 5 MB, five
times above the limit its own doc comment cited, so it could never fire.

## Decision

**Share a file, not text.** `share_text` is replaced by `share_file(path,
mimeType)`. `export_session_jsonl` now always materialises the JSONL through
`fs_copy_in` first, then hands that path to the share sheet;
`MainActivity.shareFile` converts it to a `content://` URI via `FileProvider` and
sends it as `EXTRA_STREAM` with `FLAG_GRANT_READ_URI_PERMISSION`.

**Centralise the JNI hazards in `jni_util`.** `with_jvm` attaches, runs the
closure, and clears any pending Java exception *before* its guard detaches.
`find_app_class` resolves app classes through the app class loader (taken from
the cached `AGENT_SERVICE_CLASS` ref), falling back to `find_class`. Everything
that touches JNI goes through these two, including the three previously-bare
`find_class` calls in `service_lifecycle.rs`.

## Consequences

- **Export works at any size.** Only the URI crosses Binder, so there is no
  payload ceiling and no cap to tune. The 5 MB / 256 KB constant is gone.
- **Better artefact.** The recipient gets a `.jsonl` attachment they can save,
  rather than a wall of pasted text.
- **The exported file persists** under `app_data_dir/workspace/exports/` on every
  platform, not just desktop — the receiving app reads the URI after we return,
  so the file cannot be deleted on the way out. Retention is therefore a sweep,
  not a delete-after-share: `pruneExports` (src/agent/prune-exports.ts) keeps the
  newest 5 and drops anything over 7 days old, skipping the file just written.
  Rejected alternatives for cleanup: deleting on the chooser's activity result
  (tells you the sheet closed, not that the recipient finished reading the
  stream); moving exports to `Context.getCacheDir()` (OS-reclaimable, but leaves
  the sandbox and does not bound growth on a device with free space); and serving
  the bytes from a ContentProvider pipe so nothing is written at all (cleanest in
  principle, but pipes are not seekable and common receivers stat or seek the
  descriptor).
- **`res/xml/file_paths.xml` is now ours.** Tauri's template version declares
  only `external-path` and `cache-path`; the shadow-dir copy keeps both and adds
  `root-path` entries for `/data/data/` and `/data/user/`, because Tauri resolves
  `app_data_dir` on Android to `Context.getDataDir()` (`/data/user/<n>/app.pidroid`),
  not `getFilesDir()`. Those two prefixes cover both spellings of the app's data
  dir without authorising the rest of `/data`; a bare `/data/` root would also
  authorise minting a URI for `.stronghold/`, `.vault-salt` and `settings.json`,
  which sit outside `workspace/` precisely so the agent cannot reach them.
- **A failed share is reported as a failure.** `MainActivity.shareFile` returns
  a boolean, so "no live Activity" (a designed state while the foreground service
  runs without one) and "could not mint the URI" come back as `Err` instead of
  the caller cheerfully returning `"shared"` for a sheet the user never saw.
- **`app/pidroid.pro` keeps the JNI-called statics.** Release builds have
  `isMinifyEnabled = true`, and R8 does not model JNI call sites — every method
  Rust reaches by name had no Java caller and was free to be renamed or stripped,
  which would have made Export a silent no-op in shipped builds while every debug
  build and CI job stayed green.
- **A whole class of crash is closed off.** Any JNI failure anywhere now stays an
  `Err` the caller can fall back from, instead of killing the process on detach.

## Rejected alternatives

- **Just lower the size cap.** Fixes neither the actual crash (which is
  size-independent) nor the feature: sessions over the cap would silently fall
  back to writing a file under `app_data_dir` that a phone user cannot reach.
- **Make `share_text` a sync command** so it runs on a thread with Java frames.
  Would have masked defect 1 by accident, leaves defect 2 untouched, and leaves
  the next `async` JNI command to rediscover the crash.
- **Storage Access Framework (`ACTION_CREATE_DOCUMENT`).** Better "save to a
  location I pick", but needs an activity-result round trip and does not cover
  send-to-app targets. The share sheet already includes Files/Drive.
- **MediaStore Downloads insert.** No FileProvider needed, but puts the file in
  shared storage with no chooser and no send-to-app path.

## References

- `src-tauri/src/jni_util.rs` — both hazards, documented at the source.
- `src-tauri/src/share.rs`, `MainActivity.shareFile`
- `tests/android/export-jsonl.spec.ts` — on-device regression guard (asserts the
  app PID survives an export).
- Supersedes the `share_text` mechanics described in
  [`2026-07-19-remove-redundant-share-extension.md`](2026-07-19-remove-redundant-share-extension.md);
  that decision's conclusion (Export is the single path out of the app) stands.
