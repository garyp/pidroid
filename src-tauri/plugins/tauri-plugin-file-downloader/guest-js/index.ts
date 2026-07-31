import { invoke, Channel } from "@tauri-apps/api/core";

export interface DownloadEvent {
  downloadId: number;
  status: "running" | "paused" | "complete" | "failed";
  bytesDownloaded: number;
  totalBytes: number;
  reason?: string;
  absolutePath?: string;
}
export type DownloadEntry = Omit<DownloadEvent, "reason">;

export async function startDownload(
  opts: {
    url: string;
    relativePath: string;
    headers?: Record<string, string>;
    allowMetered?: boolean;
    /** Opaque notification title/description text. On Android this is shown
     * in the plugin's own download-progress notification (Android's own
     * DownloadManager notification is suppressed — see DownloaderPlugin.kt).
     * This plugin has no concept of what is being downloaded — callers pass
     * whatever text they want shown. */
    title?: string;
    description?: string;
  },
  onEvent: (e: DownloadEvent) => void,
): Promise<{ downloadId: number }> {
  const channel = new Channel<DownloadEvent>();
  channel.onmessage = onEvent;
  return invoke("plugin:file-downloader|start_download", { ...opts, onEvent: channel });
}

export async function watchDownload(downloadId: number, onEvent: (e: DownloadEvent) => void): Promise<void> {
  const channel = new Channel<DownloadEvent>();
  channel.onmessage = onEvent;
  return invoke("plugin:file-downloader|watch_download", { downloadId, onEvent: channel });
}

export const listDownloads = () => invoke<DownloadEntry[]>("plugin:file-downloader|list_downloads");
export const cancelDownload = (downloadId: number) => invoke<void>("plugin:file-downloader|cancel_download", { downloadId });
export const removeDownload = (downloadId: number) => invoke<void>("plugin:file-downloader|remove_download", { downloadId });
export const sha256 = (absolutePath: string) => invoke<{ hex: string }>("plugin:file-downloader|sha256", { absolutePath });
export const getDownloadsRoot = () => invoke<{ path: string }>("plugin:file-downloader|get_downloads_root");
