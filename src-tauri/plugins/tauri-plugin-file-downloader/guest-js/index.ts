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
    /** Opaque notification title/description text (Android's system download
     * notification). This plugin has no concept of what is being
     * downloaded — callers pass whatever text they want shown. */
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
/**
 * `absolutePath`, when known, is a belt-and-braces cleanup hint — the
 * caller's own record of exactly which file this download resolved to. See
 * `lib.rs`'s `remove_download` doc comment for why this exists: the
 * DownloadManager row identified by `downloadId` can go stale/disappear
 * independently of the real file (this plugin renames the completed file
 * off the path DownloadManager itself tracks), so a caller reconstructing a
 * "ready" state purely from its own bookkeeping (no live row to delete
 * through) still needs a way to actually remove the file.
 */
export const removeDownload = (downloadId: number, absolutePath?: string) =>
  invoke<void>("plugin:file-downloader|remove_download", { downloadId, absolutePath });
export const sha256 = (absolutePath: string) => invoke<{ hex: string }>("plugin:file-downloader|sha256", { absolutePath });
export const getDownloadsRoot = () => invoke<{ path: string }>("plugin:file-downloader|get_downloads_root");
