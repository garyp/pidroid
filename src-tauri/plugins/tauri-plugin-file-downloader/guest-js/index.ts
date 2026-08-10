import { invoke, Channel } from "@tauri-apps/api/core";

export interface DownloadEvent {
  downloadId: number;
  status: "running" | "queued" | "retrying" | "blocked_metered" | "blocked_no_network" | "paused" | "complete" | "failed";
  bytesDownloaded: number;
  totalBytes: number;
  /** Only ever populated when `status === "failed"` — every pause/block
   * distinction is now a first-class `status` value instead (see
   * DownloaderPlugin.kt's `classifyStatus`). */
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

export async function forceResume(
  downloadId: number,
  onEvent: (e: DownloadEvent) => void,
): Promise<{ downloadId: number }> {
  const channel = new Channel<DownloadEvent>();
  channel.onmessage = onEvent;
  return invoke("plugin:file-downloader|force_resume", { downloadId, onEvent: channel });
}

export async function forceRestart(
  downloadId: number,
  onEvent: (e: DownloadEvent) => void,
): Promise<{ downloadId: number }> {
  const channel = new Channel<DownloadEvent>();
  channel.onmessage = onEvent;
  return invoke("plugin:file-downloader|force_restart", { downloadId, onEvent: channel });
}

export const pauseDownload = (downloadId: number) => invoke<void>("plugin:file-downloader|pause_download", { downloadId });

export async function unpauseDownload(
  downloadId: number,
  onEvent: (e: DownloadEvent) => void,
): Promise<{ downloadId: number }> {
  const channel = new Channel<DownloadEvent>();
  channel.onmessage = onEvent;
  return invoke("plugin:file-downloader|unpause_download", { downloadId, onEvent: channel });
}

export const listDownloads = () => invoke<DownloadEntry[]>("plugin:file-downloader|list_downloads");
export const cancelDownload = (downloadId: number) => invoke<void>("plugin:file-downloader|cancel_download", { downloadId });
export const removeDownload = (downloadId: number) => invoke<void>("plugin:file-downloader|remove_download", { downloadId });
export const sha256 = (absolutePath: string) => invoke<{ hex: string }>("plugin:file-downloader|sha256", { absolutePath });
/**
 * Atomically replaces an artifact with the staged download sitting beside it,
 * and resolves with the FINAL path (the argument minus the staging suffix —
 * the destination is derived in Rust, never passed in; see
 * `src/paths.rs`'s `staged_final_path`).
 *
 * `absolutePath` must be inside the downloads root and must end in the staging
 * suffix — `STAGED_UPDATE_SUFFIX` in `src/local-llm/catalog.ts`, which is what
 * composes it. Callers are expected to have verified the staged file's sha256
 * FIRST: this command does no hashing of its own, it just performs the swap.
 */
export const promoteStagedFile = (absolutePath: string) =>
  invoke<{ path: string }>("plugin:file-downloader|promote_staged_file", { absolutePath });
export const getDownloadsRoot = () => invoke<{ path: string }>("plugin:file-downloader|get_downloads_root");

/**
 * Deletes orphaned files under the downloads-root-relative `relativeDir` subtree
 * — everything not in `keepPaths` (downloads-root-relative paths the caller wants
 * kept) and not part of a live download. The plugin is agnostic about what the
 * files are; the caller owns `relativeDir` and the keep set. Returns how many
 * files were deleted. No-op on desktop.
 */
export const sweepOrphanedFiles = (relativeDir: string, keepPaths: readonly string[]) =>
  invoke<{ deleted: number }>("plugin:file-downloader|sweep_orphaned_files", { relativeDir, keepPaths });
