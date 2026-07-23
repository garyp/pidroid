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
 * Layer-2 (agent file-tool) decision for a mount. The read/write decision is
 * derived purely from the mount's per-mount policy (`layer2_read`/
 * `layer2_write`) — never from the driver kind or capabilities. This is the
 * per-mount-policy model (design § 6 "Per-mount policies, not per-kind"); the
 * Rust boundary (`fs_bridge.rs`) enforces the same policy independently for the
 * mounts it serves.
 *
 * `requiresApproval` is intentionally gated on the mount being worker-served
 * (a js driver): that is an enforcement-*location* detail, not an access
 * decision. Rust-served mounts run their write-approval check inside
 * `fs_bridge.rs`, so firing a second sheet in the worker would double-prompt.
 */
export function layer2FromEntry(entry: MountSnapshotEntry): Layer2Decision {
  return {
    read: entry.policy.layer2_read,
    write: entry.policy.layer2_write,
    requiresApproval: entry.driver_kind === "js" && entry.policy.requires_write_approval,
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
