// Retention sweep for session exports under the sandbox's exports/ directory.
//
// ## Why a sweep and not a delete-after-share
//
// `export_session_jsonl` writes a real file because the Android share sheet
// hands the recipient a FileProvider `content://` URI, and the recipient reads
// that URI *asynchronously* — sometimes long after the chooser closes (a mail
// client attaches immediately; a cloud client may defer until its next sync).
// Deleting once `startActivity` returns would truncate those readers, and the
// chooser's activity result tells us only that the sheet closed, not that the
// stream was consumed. So the file has to outlive the share, and cleanup has to
// be someone else's job.
//
// This is that job: cap what accumulates rather than trying to time a delete.
// It mirrors the best-effort prune sweep the worker already runs over OPFS
// session files at boot.
//
// Nothing here is load-bearing for an export — every call is best-effort and a
// failure is swallowed, because losing a retention sweep is a storage nuisance
// while failing an export is a user-visible bug.
import { invoke } from "@tauri-apps/api/core";
import type { DirEntry, FileStats } from "./mount/types";

/**
 * Sandbox-relative path of the exports directory, matching what callers pass to
 * `fs_copy_in` (and therefore what `keepPath` looks like).
 */
const EXPORTS_DIR_RELATIVE = "exports";

/**
 * Mount-registry form of the same directory, used by `fs_readdir`/`fs_stat`.
 * `fs_remove` trims the leading slash, so this form works there too.
 */
const EXPORTS_DIR = `/${EXPORTS_DIR_RELATIVE}`;

/** How many of the most recent exports to keep. */
export const EXPORT_KEEP_NEWEST = 5;

/** Age past which an export is dropped even if it is within the keep count. */
export const EXPORT_MAX_AGE_MS = 7 * 24 * 60 * 60 * 1000; // 7 days

/**
 * Delete exported `.jsonl` files beyond the newest `EXPORT_KEEP_NEWEST`, plus
 * anything older than `EXPORT_MAX_AGE_MS`.
 *
 * `keepPath` is never deleted regardless of either rule — it is the file the
 * caller just wrote and may be handing to a share sheet right now.
 *
 * Only `.jsonl` files directly in `exports/` are considered — nested directories
 * and other extensions are left alone. Note that an agent-written `.jsonl` in
 * `exports/` IS sweep-eligible: the directory is agent-writable under the same
 * auto-granted `write_export` scope, and there is nothing in the file to tell us
 * who wrote it.
 *
 * @returns the names that were removed (for tests and logging).
 */
export async function pruneExports(
  options: { keepPath?: string; now?: number } = {},
): Promise<string[]> {
  const now = options.now ?? Date.now();
  // Normalise to the sandbox-relative form the directory listing produces, so
  // the guard is anchored to a full path. A basename comparison would spare an
  // unrelated exports/<name>.jsonl when the caller wrote <other-dir>/<name>.jsonl.
  const keepPath = options.keepPath?.replace(/^\//, "");

  let entries: DirEntry[];
  try {
    entries = await invoke<DirEntry[]>("fs_readdir", { path: EXPORTS_DIR });
  } catch {
    // No exports directory yet (first export on a fresh install), or the read
    // failed. Either way there is nothing to prune.
    return [];
  }
  if (!Array.isArray(entries)) return [];

  const files = entries.filter((e) => e.is_file && e.name.endsWith(".jsonl"));

  // Sort by mtime rather than by the timestamp in the filename: a caller-supplied
  // outputPath need not follow the `<sessionId>-<timestamp>.jsonl` convention.
  // A file whose stat fails gets mtime 0, which sorts it oldest — it is then
  // pruned by count but never by age, so an unreadable stat can't cause a
  // surprise deletion of something recent.
  const stated = await Promise.all(
    files.map(async (f) => {
      let modified = 0;
      try {
        const stats = await invoke<FileStats>("fs_stat", { path: `${EXPORTS_DIR}/${f.name}` });
        modified = stats.modified_ms ?? 0;
      } catch {
        /* leave modified at 0 */
      }
      return { name: f.name, modified };
    }),
  );
  stated.sort((a, b) => b.modified - a.modified); // newest first

  const removed: string[] = [];
  for (let i = 0; i < stated.length; i++) {
    const file = stated[i]!;
    if (`${EXPORTS_DIR_RELATIVE}/${file.name}` === keepPath) continue;
    const overCount = i >= EXPORT_KEEP_NEWEST;
    const tooOld = file.modified > 0 && now - file.modified > EXPORT_MAX_AGE_MS;
    if (!overCount && !tooOld) continue;
    try {
      await invoke("fs_remove", { path: `${EXPORTS_DIR}/${file.name}` });
      removed.push(file.name);
    } catch {
      /* best-effort: a file we cannot delete is not worth failing an export */
    }
  }
  return removed;
}
