use std::collections::HashMap;
use tauri::{
    ipc::Channel,
    plugin::{Builder, TauriPlugin},
    AppHandle, Manager, Runtime,
};

mod models;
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
    on_event: Channel<DownloadEvent>,
) -> std::result::Result<StartDownloadResponse, String> {
    let payload = StartDownloadRequest { url, relative_path, headers, allow_metered };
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

#[tauri::command]
async fn remove_download<R: Runtime>(
    app: AppHandle<R>,
    download_id: i64,
) -> std::result::Result<(), String> {
    app.file_downloader()
        .remove_download(download_id)
        .map_err(Into::into)
}

/// Pure local-filesystem hashing — identical on every platform, so unlike
/// the other commands this never touches the desktop/mobile `FileDownloader`
/// split.
#[tauri::command]
async fn sha256<R: Runtime>(
    _app: AppHandle<R>,
    absolute_path: String,
) -> std::result::Result<Sha256Response, String> {
    self::sha256::sha256_file(&absolute_path).map(|hex| Sha256Response { hex })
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
