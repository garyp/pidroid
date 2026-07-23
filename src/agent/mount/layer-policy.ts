// src/agent/mount/layer-policy.ts
//
// The layer-2 (agent file-tool) access decision for a mount, derived from the
// mount's per-mount policy. Access control is keyed on policy fields, never on
// driver kind (design § 6). The old per-kind allowlist (LayerDispatchPolicy /
// layer2V1 / layer3V1) was removed once every layer moved to per-mount policy.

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
