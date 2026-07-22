// src/agent/mount/layer-policy.ts
//
// Per-layer dispatch policy. Each layer (1, 2, 3) carries an allowlist of
// driver kinds it's willing to dispatch to. Drivers don't know about layers;
// the policy lives entirely on the layer side.

import type { MountSnapshotEntry } from "./types";

export interface Layer2Decision {
  read: boolean;
  write: boolean;
  requiresApproval: boolean;
}

/**
 * Layer-2 (agent file-tool) decision for a mount. JS mounts carry an explicit
 * per-mount policy (Rust never sees their traffic, so the worker enforces it).
 * Rust mounts keep enforcing approval in fs_bridge.rs, so we never fire a
 * second worker-side sheet for them.
 */
export function layer2FromEntry(entry: MountSnapshotEntry): Layer2Decision {
  if (entry.driver_kind !== "js") {
    return { read: true, write: entry.capabilities.writable, requiresApproval: false };
  }
  return {
    read: entry.policy.layer2_read,
    write: entry.policy.layer2_write,
    requiresApproval: entry.policy.requires_write_approval,
  };
}

export class LayerDispatchPolicy {
  public readonly allowedKinds: ReadonlySet<string>;

  constructor(
    public readonly layerName: string,
    kinds: readonly string[],
  ) {
    this.allowedKinds = new Set(kinds);
  }

  static fromList(layerName: string, kinds: readonly string[]): LayerDispatchPolicy {
    return new LayerDispatchPolicy(layerName, kinds);
  }

  /** v1 layer-2 (agent read-tool) policy. Excludes js:opfs (see spec § 7.4). */
  static layer2V1(): LayerDispatchPolicy {
    return LayerDispatchPolicy.fromList("agent read-tool", [
      "sandbox", "bundled_resources", "js:memfs",
    ]);
  }

  allows(driverKind: string): boolean {
    return this.allowedKinds.has(driverKind);
  }
}
