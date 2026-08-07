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

/// `absolute_path`, when given, is a belt-and-braces cleanup hint: the
/// caller's own record of exactly which file this download resolved to.
///
/// Why this exists (not just `download_id`): `DownloaderPlugin.kt` downloads
/// to a temp path and atomically renames it onto the caller's real
/// destination once complete (see that file's `TEMP_SUFFIX` doc comment) —
/// Android's `DownloadManager` is never told about the renamed-to location,
/// so its own row still records the (now-gone) temp path. That row can go
/// stale or disappear independently of the app (e.g. a user clearing it from
/// the system Downloads UI) without the real file being touched at all —
/// `DownloadManager.remove()` only ever deletes what it thinks it owns.
/// `LocalModelSection.tsx` can therefore reconstruct a slot as "ready" purely
/// from its own on-device bookkeeping even when `list_downloads()` no longer
/// reports a matching row, and its Delete action needs a way to actually
/// remove the file in that case. Validated against the downloads root the
/// same way `sha256`'s `absolute_path` is (fail closed on a bad path, never
/// silently ignored) before being forwarded to the platform implementation.
#[tauri::command]
async fn remove_download<R: Runtime>(
    app: AppHandle<R>,
    download_id: i64,
    absolute_path: Option<String>,
) -> std::result::Result<(), String> {
    let validated_path = match absolute_path {
        Some(path) => {
            let root = app.file_downloader().get_downloads_root().map_err(String::from)?.path;
            Some(paths::ensure_within_root(&root, &path)?.to_string_lossy().into_owned())
        }
        None => None,
    };
    app.file_downloader()
        .remove_download(download_id, validated_path)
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

#[tauri::command]
async fn get_downloads_root<R: Runtime>(
    app: AppHandle<R>,
) -> std::result::Result<DownloadsRootResponse, String> {
    app.file_downloader().get_downloads_root().map_err(Into::into)
}

/// Initializes the file-downloader plugin.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("file-downloader")
        .invoke_handler(tauri::generate_handler![
            start_download,
            watch_download,
            list_downloads,
            cancel_download,
            remove_download,
            sha256,
            get_downloads_root,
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
