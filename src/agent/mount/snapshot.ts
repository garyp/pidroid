// src/agent/mount/snapshot.ts
import { invoke } from "@tauri-apps/api/core";
import type { MountSnapshot } from "./types";

let SNAPSHOT: Readonly<MountSnapshot> | null = null;

/**
 * Fetch the mount snapshot from Rust and freeze it. Idempotent: returns the
 * cached snapshot on subsequent calls. Must be called at worker boot before
 * any fs dispatch uses the snapshot.
 */
export async function loadMountSnapshot(): Promise<Readonly<MountSnapshot>> {
  if (SNAPSHOT) return SNAPSHOT;
  const raw = await invoke<MountSnapshot>("list_mounts");
  SNAPSHOT = freezeDeep(raw);
  return SNAPSHOT;
}

export function getMountSnapshot(): Readonly<MountSnapshot> {
  if (!SNAPSHOT) {
    throw new Error("mount snapshot not loaded — call loadMountSnapshot() at worker boot");
  }
  return SNAPSHOT;
}

/**
 * Test-only seam: install a pre-built snapshot without invoking Rust.  Pass
 * `null` to clear (e.g. between tests).  Production code paths must continue
 * using `loadMountSnapshot()` so the cached snapshot reflects the Rust
 * registry's frozen entries.
 */
export function setMountSnapshotForTests(snapshot: Readonly<MountSnapshot> | null): void {
  SNAPSHOT = snapshot === null ? null : freezeDeep(snapshot);
}

function freezeDeep<T>(obj: T): Readonly<T> {
  Object.freeze(obj);
  for (const key of Object.keys(obj as object) as Array<keyof T>) {
    const val = obj[key];
    if (val !== null && typeof val === "object") freezeDeep(val as any);
  }
  return obj;
}
