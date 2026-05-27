// src/stubs/opfs-path-migration.ts
//
// One-shot migration: moves PiDroid-managed OPFS files to /home/user/.pi/
// paths. Runs at worker boot before OpfsDriver registration (Plan B). Idempotent
// via marker file. Web Locks (Task 0.4) serialize concurrent migrations across
// main- and service-worker boots.

import { OLD_TO_NEW_PATHS, PATH_MIGRATION_MARKER } from "./opfs-paths";

async function resolveDir(parts: string[], create: boolean): Promise<FileSystemDirectoryHandle | null> {
  let dir = await navigator.storage.getDirectory();
  for (const part of parts) {
    try {
      dir = await dir.getDirectoryHandle(part, { create });
    } catch (e) {
      if ((e as DOMException).name === "NotFoundError") return null;
      throw e;
    }
  }
  return dir;
}

function splitPath(path: string): { dirParts: string[]; name: string } {
  const parts = path.replace(/^\/+/, "").split("/").filter(Boolean);
  const name = parts.pop()!;
  return { dirParts: parts, name };
}

async function readBytes(path: string): Promise<Uint8Array | null> {
  const { dirParts, name } = splitPath(path);
  const dir = await resolveDir(dirParts, false);
  if (!dir) return null;
  let fh: FileSystemFileHandle;
  try {
    fh = await dir.getFileHandle(name);
  } catch (e) {
    if ((e as DOMException).name === "NotFoundError") return null;
    throw e;
  }
  const file = await fh.getFile();
  return new Uint8Array(await file.arrayBuffer());
}

async function writeBytes(path: string, bytes: Uint8Array): Promise<void> {
  const { dirParts, name } = splitPath(path);
  const dir = await resolveDir(dirParts, true);
  if (!dir) throw new Error(`opfs-migration: failed to create ${dirParts.join("/")}`);
  const fh = await dir.getFileHandle(name, { create: true });
  const writable = await fh.createWritable();
  await writable.write(bytes.slice());
  await writable.close();
}

async function removeEntry(path: string): Promise<void> {
  const { dirParts, name } = splitPath(path);
  const dir = await resolveDir(dirParts, false);
  if (!dir) return;
  try {
    await dir.removeEntry(name);
  } catch (e) {
    if ((e as DOMException).name !== "NotFoundError") throw e;
  }
}

async function markerExists(): Promise<boolean> {
  return (await readBytes(PATH_MIGRATION_MARKER)) !== null;
}

async function writeMarker(): Promise<void> {
  await writeBytes(PATH_MIGRATION_MARKER, new TextEncoder().encode("v1"));
}

/**
 * Move files from the old PiDroid OPFS layout to the new /home/user/.pi/-based
 * layout. Idempotent: subsequent calls observe the marker and no-op.
 *
 * Per-path semantics: move-if-source-exists. If the source file is missing
 * (because it was never created), this is a no-op for that path.
 */
export async function runOpfsMigration(): Promise<void> {
  if (await markerExists()) return;
  for (const [oldPath, newPath] of OLD_TO_NEW_PATHS) {
    const bytes = await readBytes(oldPath);
    if (bytes === null) continue;
    await writeBytes(newPath, bytes);
    await removeEntry(oldPath);
  }
  await writeMarker();
}

/**
 * Serialize `runOpfsMigration()` via Web Locks. Required at worker boot when
 * the main-thread WebView's worker and the AgentService's service worker can
 * race during the foreground-service permission-denial fallback path.
 *
 * The lock name is origin-scoped, so the same lock instance serializes both
 * workers (they share OPFS origin).
 */
export async function runOpfsMigrationWithLock(): Promise<void> {
  await navigator.locks.request("pidroid-opfs-migration-v1", async () => {
    await runOpfsMigration();
  });
}
