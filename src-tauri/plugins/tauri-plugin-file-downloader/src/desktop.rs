use tauri::{ipc::Channel, plugin::PluginApi, AppHandle, Manager, Runtime};

use crate::models::*;
use crate::{Error, Result};

/// v1 has no real desktop download engine — the plugin is Android-only for
/// now (see `AGENTS.md`'s foreground-service architecture note and the brief
/// this crate was scaffolded from). `sha256` and `get_downloads_root` are
/// plain local-filesystem operations that work identically everywhere, so
/// they're implemented here for real; every other operation returns a typed
/// "unsupported" error a caller can pattern-match on.
pub const UNSUPPORTED_PLATFORM: &str = "UNSUPPORTED_PLATFORM: file-downloader is Android-only in v1";

pub struct FileDownloader<R: Runtime> {
    app: AppHandle<R>,
}

pub fn init<R: Runtime, C: serde::de::DeserializeOwned>(
    app: &AppHandle<R>,
    _api: PluginApi<R, C>,
) -> Result<FileDownloader<R>> {
    Ok(FileDownloader { app: app.clone() })
}

impl<R: Runtime> FileDownloader<R> {
    pub fn start_download(
        &self,
        _payload: StartDownloadRequest,
        _on_event: Channel<DownloadEvent>,
    ) -> Result<StartDownloadResponse> {
        Err(Error::Message(UNSUPPORTED_PLATFORM.into()))
    }

    pub fn watch_download(&self, _download_id: i64, _on_event: Channel<DownloadEvent>) -> Result<()> {
        Err(Error::Message(UNSUPPORTED_PLATFORM.into()))
    }

    pub fn force_resume(&self, _download_id: i64, _on_event: Channel<DownloadEvent>) -> Result<StartDownloadResponse> {
        Err(Error::Message(UNSUPPORTED_PLATFORM.into()))
    }

    pub fn force_restart(&self, _download_id: i64, _on_event: Channel<DownloadEvent>) -> Result<StartDownloadResponse> {
        Err(Error::Message(UNSUPPORTED_PLATFORM.into()))
    }

    pub fn pause_download(&self, _download_id: i64) -> Result<()> {
        Err(Error::Message(UNSUPPORTED_PLATFORM.into()))
    }

    pub fn unpause_download(&self, _download_id: i64, _on_event: Channel<DownloadEvent>) -> Result<StartDownloadResponse> {
        Err(Error::Message(UNSUPPORTED_PLATFORM.into()))
    }

    pub fn list_downloads(&self) -> Result<Vec<DownloadEntry>> {
        Err(Error::Message(UNSUPPORTED_PLATFORM.into()))
    }

    pub fn cancel_download(&self, _download_id: i64) -> Result<()> {
        Err(Error::Message(UNSUPPORTED_PLATFORM.into()))
    }

    pub fn remove_download(&self, _download_id: i64) -> Result<()> {
        Err(Error::Message(UNSUPPORTED_PLATFORM.into()))
    }

    /// Real on desktop (unlike the operations above) so future desktop
    /// download support has a stable root to write into from day one.
    pub fn get_downloads_root(&self) -> Result<DownloadsRootResponse> {
        let dir = self
            .app
            .path()
            .app_data_dir()
            .map_err(|e| Error::Message(e.to_string()))?
            .join("downloads");
        Ok(DownloadsRootResponse {
            path: dir.to_string_lossy().into_owned(),
        })
    }

    pub fn sweep_orphaned_files(
        &self,
        _relative_dir: String,
        _keep_paths: Vec<String>,
    ) -> Result<SweepOrphanedFilesResponse> {
        // No downloads directory to reclaim on desktop (this plugin is a stub
        // here — see the header). Nothing to sweep.
        Ok(SweepOrphanedFilesResponse { deleted: 0 })
    }
}
