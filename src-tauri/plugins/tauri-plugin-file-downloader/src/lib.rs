use std::collections::HashMap;
use tauri::{
    ipc::Channel,
    plugin::{Builder, TauriPlugin},
    AppHandle, Manager, Runtime,
};

mod models;
mod paths;
mod sha256;

#[cfg(desktop)]
mod desktop;
#[cfg(mobile)]
mod mobile;

pub use models::*;

#[cfg(desktop)]
use desktop::FileDownloader;
#[cfg(mobile)]
use mobile::FileDownloader;

/// Plugin-local error type. The rest of this codebase's Tauri commands
/// return `Result<T, String>` directly (see `src/fs_bridge.rs`,
/// `src/llm_request.rs`); this type exists only so the `run_mobile_plugin`
/// call sites in `mobile.rs` get a `?`/`Into`-friendly conversion from
/// `tauri::plugin::mobile::PluginInvokeError` before every command below
/// converts back to that plain-`String` convention at the outer boundary.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("{0}")]
    Message(String),
    #[cfg(mobile)]
    #[error(transparent)]
    PluginInvoke(#[from] tauri::plugin::mobile::PluginInvokeError),
}

impl From<Error> for String {
    fn from(err: Error) -> String {
        err.to_string()
    }
}

pub(crate) type Result<T> = std::result::Result<T, Error>;

/// Accessor for the platform-specific `FileDownloader` handle `init()`
/// stashes in Tauri's state container via `.manage()`.
trait FileDownloaderExt<R: Runtime> {
    fn file_downloader(&self) -> &FileDownloader<R>;
}

impl<R: Runtime, T: Manager<R>> FileDownloaderExt<R> for T {
    fn file_downloader(&self) -> &FileDownloader<R> {
        self.state::<FileDownloader<R>>().inner()
    }
}

#[tauri::command]
async fn start_download<R: Runtime>(
    app: AppHandle<R>,
    url: String,
    relative_path: String,
    headers: Option<HashMap<String, String>>,
    allow_metered: Option<bool>,
    title: Option<String>,
    description: Option<String>,
    on_event: Channel<DownloadEvent>,
) -> std::result::Result<StartDownloadResponse, String> {
    // Containment check BEFORE dispatch, so it applies to every platform impl
    // (the Android side joins this straight onto its downloads root — see
    // `DownloaderPlugin.kt`'s `File(root, args.relativePath)`, which carries
    // its own belt-and-braces canonical-prefix check for when the plugin is
    // extracted and used standalone).
    paths::validate_relative_path(&relative_path)?;
    let payload = StartDownloadRequest { url, relative_path, headers, allow_metered, title, description };
    app.file_downloader()
        .start_download(payload, on_event)
        .map_err(Into::into)
}

#[tauri::command]
async fn watch_download<R: Runtime>(
    app: AppHandle<R>,
    download_id: i64,
    on_event: Channel<DownloadEvent>,
) -> std::result::Result<(), String> {
    app.file_downloader()
        .watch_download(download_id, on_event)
        .map_err(Into::into)
}

#[tauri::command]
async fn force_resume<R: Runtime>(
    app: AppHandle<R>,
    download_id: i64,
    on_event: Channel<DownloadEvent>,
) -> std::result::Result<StartDownloadResponse, String> {
    app.file_downloader()
        .force_resume(download_id, on_event)
        .map_err(Into::into)
}

#[tauri::command]
async fn force_restart<R: Runtime>(
    app: AppHandle<R>,
    download_id: i64,
    on_event: Channel<DownloadEvent>,
) -> std::result::Result<StartDownloadResponse, String> {
    app.file_downloader()
        .force_restart(download_id, on_event)
        .map_err(Into::into)
}

#[tauri::command]
async fn pause_download<R: Runtime>(
    app: AppHandle<R>,
    download_id: i64,
) -> std::result::Result<(), String> {
    app.file_downloader()
        .pause_download(download_id)
        .map_err(Into::into)
}

#[tauri::command]
async fn unpause_download<R: Runtime>(
    app: AppHandle<R>,
    download_id: i64,
    on_event: Channel<DownloadEvent>,
) -> std::result::Result<StartDownloadResponse, String> {
    app.file_downloader()
        .unpause_download(download_id, on_event)
        .map_err(Into::into)
}

#[tauri::command]
async fn list_downloads<R: Runtime>(
    app: AppHandle<R>,
) -> std::result::Result<Vec<DownloadEntry>, String> {
    app.file_downloader().list_downloads().map_err(Into::into)
}

#[tauri::command]
async fn cancel_download<R: Runtime>(
    app: AppHandle<R>,
    download_id: i64,
) -> std::result::Result<(), String> {
    app.file_downloader()
        .cancel_download(download_id)
        .map_err(Into::into)
}

#[tauri::command]
async fn remove_download<R: Runtime>(
    app: AppHandle<R>,
    download_id: i64,
) -> std::result::Result<(), String> {
    app.file_downloader()
        .remove_download(download_id)
        .map_err(Into::into)
}

/// Hashes a file inside the downloads root.
///
/// The hashing itself is pure local filesystem work, identical on every
/// platform. The **containment check is not**: this command exists to verify
/// downloaded artifacts (`LocalModelSection.tsx` compares the hash of a
/// just-completed download against `catalog-data.json`'s pinned `sha256`), and
/// hashing an arbitrary absolute path would make it a content-hash/existence
/// oracle for any file the app process can read — a way around the Rust-side
/// fs sandbox that `docs/architecture/security.md` describes for every other
/// file-reading path in the app.
///
/// The root is obtained from the platform `FileDownloader` (desktop:
/// `app_data_dir/downloads`; Android: a JNI hop to `DownloaderPlugin.kt`'s
/// `getDownloadsRoot`, which is the only place that knows
/// `getExternalFilesDir(null)/downloads`) rather than recomputed here, so
/// there is exactly ONE root-resolution mechanism per platform and no
/// duplicated Android path logic in Rust. `absolutePath` stays the argument —
/// the guest-js signature is unchanged, so `LocalModelSection.tsx`, the E2E
/// mocks and `tests/android/file-downloader.spec.ts` (which hashes the
/// `absolutePath` DownloadManager reports, always inside the root) all keep
/// working as-is.
#[tauri::command]
async fn sha256<R: Runtime>(
    app: AppHandle<R>,
    absolute_path: String,
) -> std::result::Result<Sha256Response, String> {
    let root = app
        .file_downloader()
        .get_downloads_root()
        .map_err(String::from)?
        .path;
    let path = paths::ensure_within_root(&root, &absolute_path)?;
    // Hashing a multi-GB model file is squarely CPU/IO-bound; running it
    // inline in this async fn would tie up a tokio worker thread (shared
    // with every other in-flight command) for the whole duration instead of
    // the dedicated blocking-task pool.
    let hex = tokio::task::spawn_blocking(move || self::sha256::sha256_file(&path.to_string_lossy()))
        .await
        .map_err(|e| e.to_string())??;
    Ok(Sha256Response { hex })
}

/// Atomically promotes a staged download onto the artifact it stages for.
///
/// Implemented here in Rust for BOTH platforms rather than dispatched through
/// the platform `FileDownloader` (the same shape `sha256` above uses, and for
/// the same reason): a same-directory rename is plain local-filesystem work
/// that behaves identically everywhere, and `DownloadManager` — the one thing
/// that genuinely needs the Android JNI hop — has no part in it. The Kotlin
/// side is not involved at all; the file it produced is already sitting at the
/// staging path by the time this runs.
///
/// This is the "verified-before-swap" half of the stale-artifact update flow
/// (`LocalModelSection.tsx`): the caller downloads an update to
/// `<artifact><STAGED_UPDATE_SUFFIX>`, hashes THAT, and only calls this once
/// the bytes match the catalog's pinned sha256. Until then the artifact in use
/// is untouched, so a failed/cancelled/interrupted update leaves the device
/// exactly as it was.
///
/// Three constraints, in order:
/// 1. the staging path must be inside the downloads root (`ensure_within_root`,
///    same containment rule and same rationale as `sha256` above — this
///    command MOVES files, so an unconstrained path would be strictly worse
///    than a hash oracle);
/// 2. the destination is DERIVED by stripping the suffix, never supplied
///    (see `paths::staged_final_path`);
/// 3. the destination is re-checked against the root as well — belt and
///    braces, since stripping a suffix cannot escape a directory but a future
///    change to the derivation must not be able to either.
///
/// `std::fs::rename` maps to POSIX `rename(2)`, which atomically REPLACES an
/// existing destination: there is no instant at which the artifact path is
/// missing or half-written, and a reader that already has the old file open
/// (llama.cpp's mmap of a loaded model) keeps reading the old inode until it
/// closes it.
#[tauri::command]
async fn promote_staged_file<R: Runtime>(
    app: AppHandle<R>,
    absolute_path: String,
) -> std::result::Result<PromoteStagedFileResponse, String> {
    let root = app
        .file_downloader()
        .get_downloads_root()
        .map_err(String::from)?
        .path;
    let staged = paths::ensure_within_root(&root, &absolute_path)?;
    let final_path = paths::staged_final_path(&absolute_path)?;
    paths::ensure_within_root(&root, &final_path.to_string_lossy())?;

    // spawn_blocking for the same reason `sha256` uses it: this runs on a
    // multi-gigabyte model file, and while a same-filesystem rename is cheap,
    // it is still a blocking syscall on a thread shared with every other
    // in-flight command.
    let renamed_to = final_path.clone();
    tokio::task::spawn_blocking(move || std::fs::rename(&staged, &renamed_to).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())??;

    Ok(PromoteStagedFileResponse {
        path: final_path.to_string_lossy().into_owned(),
    })
}

#[tauri::command]
async fn get_downloads_root<R: Runtime>(
    app: AppHandle<R>,
) -> std::result::Result<DownloadsRootResponse, String> {
    app.file_downloader().get_downloads_root().map_err(Into::into)
}

#[tauri::command]
async fn sweep_orphaned_files<R: Runtime>(
    app: AppHandle<R>,
    relative_dir: String,
    keep_paths: Vec<String>,
) -> std::result::Result<SweepOrphanedFilesResponse, String> {
    app.file_downloader()
        .sweep_orphaned_files(relative_dir, keep_paths)
        .map_err(Into::into)
}

/// Initializes the file-downloader plugin.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("file-downloader")
        .invoke_handler(tauri::generate_handler![
            start_download,
            watch_download,
            force_resume,
            force_restart,
            pause_download,
            unpause_download,
            list_downloads,
            cancel_download,
            remove_download,
            sha256,
            promote_staged_file,
            get_downloads_root,
            sweep_orphaned_files,
        ])
        .setup(|app, api| {
            #[cfg(mobile)]
            let file_downloader = mobile::init(app, api)?;
            #[cfg(desktop)]
            let file_downloader = desktop::init(app, api)?;
            app.manage(file_downloader);
            Ok(())
        })
        .build()
}
