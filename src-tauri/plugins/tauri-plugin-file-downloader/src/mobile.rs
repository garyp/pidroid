use serde::{de::DeserializeOwned, Serialize};
use std::collections::HashMap;
use tauri::{
    ipc::Channel,
    plugin::{PluginApi, PluginHandle},
    AppHandle, Runtime,
};

use crate::models::*;
use crate::Result;

const PLUGIN_IDENTIFIER: &str = "app.pidroid.plugins.downloader";

pub fn init<R: Runtime, C: DeserializeOwned>(
    _app: &AppHandle<R>,
    api: PluginApi<R, C>,
) -> Result<FileDownloader<R>> {
    let handle = api.register_android_plugin(PLUGIN_IDENTIFIER, "DownloaderPlugin")?;
    Ok(FileDownloader(handle))
}

/// Android-side handle. The Kotlin plugin class (`DownloaderPlugin`, added in
/// a later task) is what actually owns downloads; every method here is a
/// thin `run_mobile_plugin` forward using the same camelCase command names
/// the guest-js bindings invoke, so the wire shape stays one name in two
/// places instead of three.
pub struct FileDownloader<R: Runtime>(PluginHandle<R>);

// A locally-Serialize'd mirror of `StartDownloadRequest` (which is
// Deserialize-only — it models the shape the *guest-js* command args
// deserialize from, not something this crate re-serializes) plus the event
// channel, sent as one payload to `run_mobile_plugin`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StartDownloadArgs {
    url: String,
    relative_path: String,
    headers: Option<HashMap<String, String>>,
    allow_metered: Option<bool>,
    title: Option<String>,
    description: Option<String>,
    on_event: Channel<DownloadEvent>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WatchDownloadArgs {
    download_id: i64,
    on_event: Channel<DownloadEvent>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DownloadIdArgs {
    download_id: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ForceResumeArgs {
    download_id: i64,
    on_event: Channel<DownloadEvent>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ForceRestartArgs {
    download_id: i64,
    on_event: Channel<DownloadEvent>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UnpauseDownloadArgs {
    download_id: i64,
    on_event: Channel<DownloadEvent>,
}

impl<R: Runtime> FileDownloader<R> {
    pub fn start_download(
        &self,
        payload: StartDownloadRequest,
        on_event: Channel<DownloadEvent>,
    ) -> Result<StartDownloadResponse> {
        let StartDownloadRequest { url, relative_path, headers, allow_metered, title, description } = payload;
        self.0
            .run_mobile_plugin(
                "startDownload",
                StartDownloadArgs { url, relative_path, headers, allow_metered, title, description, on_event },
            )
            .map_err(Into::into)
    }

    pub fn watch_download(&self, download_id: i64, on_event: Channel<DownloadEvent>) -> Result<()> {
        self.0
            .run_mobile_plugin("watchDownload", WatchDownloadArgs { download_id, on_event })
            .map_err(Into::into)
    }

    pub fn force_resume(&self, download_id: i64, on_event: Channel<DownloadEvent>) -> Result<StartDownloadResponse> {
        self.0
            .run_mobile_plugin("forceResume", ForceResumeArgs { download_id, on_event })
            .map_err(Into::into)
    }

    pub fn force_restart(&self, download_id: i64, on_event: Channel<DownloadEvent>) -> Result<StartDownloadResponse> {
        self.0
            .run_mobile_plugin("forceRestart", ForceRestartArgs { download_id, on_event })
            .map_err(Into::into)
    }

    pub fn pause_download(&self, download_id: i64) -> Result<()> {
        self.0
            .run_mobile_plugin("pauseDownload", DownloadIdArgs { download_id })
            .map_err(Into::into)
    }

    pub fn unpause_download(&self, download_id: i64, on_event: Channel<DownloadEvent>) -> Result<StartDownloadResponse> {
        self.0
            .run_mobile_plugin("unpauseDownload", UnpauseDownloadArgs { download_id, on_event })
            .map_err(Into::into)
    }

    pub fn list_downloads(&self) -> Result<Vec<DownloadEntry>> {
        self.0
            .run_mobile_plugin("listDownloads", ())
            .map_err(Into::into)
    }

    pub fn cancel_download(&self, download_id: i64) -> Result<()> {
        self.0
            .run_mobile_plugin("cancelDownload", DownloadIdArgs { download_id })
            .map_err(Into::into)
    }

    pub fn remove_download(&self, download_id: i64) -> Result<()> {
        self.0
            .run_mobile_plugin("removeDownload", DownloadIdArgs { download_id })
            .map_err(Into::into)
    }

    pub fn get_downloads_root(&self) -> Result<DownloadsRootResponse> {
        self.0
            .run_mobile_plugin("getDownloadsRoot", ())
            .map_err(Into::into)
    }

    pub fn sweep_orphaned_files(
        &self,
        relative_dir: String,
        keep_paths: Vec<String>,
    ) -> Result<SweepOrphanedFilesResponse> {
        self.0
            .run_mobile_plugin("sweepOrphanedFiles", SweepOrphanedFilesArgs { relative_dir, keep_paths })
            .map_err(Into::into)
    }
}
