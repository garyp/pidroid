// src/agent/mount/types.ts
//
// TS mirror of the Rust mount types in src-tauri/src/mount/. Snapshot fetched
// at worker boot via invoke("list_mounts"). See spec § 3.6.

export interface Capabilities {
  readable: boolean;
  writable: boolean;
}

export interface MountPolicy {
  layer2_read: boolean;
  layer2_write: boolean;
  requires_write_approval: boolean;
}

export interface MountSnapshotEntry {
  prefix: string;
  // Rust driver kinds: "sandbox", "bundled_resources", etc.
  // JS driver kinds collapse to "js" with js_driver_id populated.
  driver_kind: string;
  js_driver_id?: string;
  capabilities: Capabilities;
  policy: MountPolicy;
}

export interface MountSnapshot {
  version: number;
  entries: MountSnapshotEntry[];  // sorted by prefix length descending
  child_mounts: Record<string, Array<[string, string]>>;  // parent → [(segment, kind)]
}

/**
 * Dispatcher-owned per-call context threaded through every driver method.
 * Currently empty — the WASI subprocess field it once carried was retired with
 * the bash/WASI subsystem. Kept as the extension point for future per-call
 * metadata so the driver interface doesn't have to change to add one.
 */
export type FsCallContext = Record<string, never>;

export interface DirEntry {
  name: string;
  is_file: boolean;
  is_dir: boolean;
  size: number;
}

export interface FileStats {
  is_file: boolean;
  is_dir: boolean;
  size: number;
  modified_ms: number | null;
}
