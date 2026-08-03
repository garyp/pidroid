use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartDownloadRequest {
    pub url: String,
    pub relative_path: String,
    pub headers: Option<std::collections::HashMap<String, String>>,
    pub allow_metered: Option<bool>,
    /// Opaque caller-supplied notification text (system download
    /// notification title/description). This plugin never inspects or
    /// derives meaning from these — see `DownloaderPlugin.kt`'s
    /// `StartDownloadArgs` doc comment.
    pub title: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DownloadEvent {
    pub download_id: i64,
    pub status: String, // "running" | "queued" | "retrying" | "blocked_metered" | "blocked_no_network" | "paused" | "complete" | "failed"
    pub bytes_downloaded: i64,
    pub total_bytes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub absolute_path: Option<String>,
}

/// Same shape as `DownloadEvent` minus `reason` — one entry in `listDownloads()`'s
/// result. Kept as its own type (rather than reusing `DownloadEvent`) so the
/// wire shape can't silently grow a `reason` field call sites don't expect.
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DownloadEntry {
    pub download_id: i64,
    pub status: String,
    pub bytes_downloaded: i64,
    pub total_bytes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub absolute_path: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartDownloadResponse {
    pub download_id: i64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Sha256Response {
    pub hex: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadsRootResponse {
    pub path: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SweepOrphanedFilesArgs {
    /// Downloads-root-relative directory to sweep.
    pub relative_dir: String,
    /// Downloads-root-relative paths the sweep must preserve.
    pub keep_paths: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SweepOrphanedFilesResponse {
    pub deleted: i64,
}

/// `promote_staged_file`'s result: the FINAL absolute path the staging file
/// now lives at (the caller-supplied staging path minus
/// [`crate::paths::STAGED_UPDATE_SUFFIX`]). Returned rather than left implicit
/// so the caller records the path the promotion actually produced instead of
/// re-deriving the same string transform a second time on the JS side.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromoteStagedFileResponse {
    pub path: String,
}
