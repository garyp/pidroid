// src/agent/mount/layer-dispatcher.ts
//
// Per-layer worker-side fs dispatcher. Consults the snapshot, applies the
// per-mount layer-2 policy (layer2FromEntry), then either dispatches locally
// to a JS driver or invokes Rust's fs commands (which dispatch via Rust's own
// registry). Writes that require approval call `ensureApproved` before
// dispatch; Rust (non-js) mounts never trigger worker-side approval — Rust
// enforces its own approval in fs_bridge.rs.

import type { invoke as TauriInvoke } from "@tauri-apps/api/core";
import { matchMount, normalizePath } from "./path";
import type { MountSnapshot, DirEntry, FileStats } from "./types";
import { layer2FromEntry, LayerDispatchPolicy } from "./layer-policy";
import type { JsDriverRegistry } from "./js-driver-registry";
import { isFsNotFoundError } from "../execution-env-adapter";
import { encodeBinaryEnvelope, invokeResultToBytes, wrapBinaryInvokeBody } from "../../lib/binary-envelope";
import { sha256Hex } from "../extension-hash";
import { parseCapabilityManifest } from "../extension-capabilities";

const EXT_BUNDLE_RE = /^\/home\/user\/\.pi\/resources\/extensions\/([^/]+)\.js$/;

export class LayerDispatcher {
  constructor(
    private snapshot: MountSnapshot,
    private jsDrivers: JsDriverRegistry,
    private invokeFn: typeof TauriInvoke,
    private ensureApproved: (action: string, target: string) => Promise<void>,
    private recordExtensionPin: (name: string, hash: string, capabilities: string[]) => Promise<void> = async () => {},
    // Filters which child mounts are visible as synthetic parent directories.
    // Layer 2 (the agent's file tools) sees sandbox/bundled_resources but not
    // js:opfs — see spec § 3.5 "Per-layer filtering (confidentiality)".
    private policy: LayerDispatchPolicy = LayerDispatchPolicy.layer2V1(),
  ) {}

  async readFile(path: string): Promise<Uint8Array> {
    const { entry, rel, decision } = this.decide(path);
    if (!decision.read) this.denyRead(entry.prefix);
    if (entry.driver_kind === "js") {
      const drv = this.requireAsyncDriver(entry.js_driver_id!, kindString(entry), entry.prefix);
      return drv.readFile(rel, {});
    }
    const result = await this.invokeFn("fs_read_bytes", { path });
    return invokeResultToBytes(result);
  }

  async exists(path: string): Promise<boolean> {
    const { entry, rel, decision } = this.decide(path);
    if (!decision.read) this.denyRead(entry.prefix);
    // A path that is a strict parent of an allowed child mount exists as a
    // directory even if the underlying mount has nothing there.
    if (this.hasSyntheticChildren(path)) return true;
    if (entry.driver_kind === "js") {
      const drv = this.requireAsyncDriver(entry.js_driver_id!, kindString(entry), entry.prefix);
      return drv.exists(rel, {});
    }
    return this.invokeFn<boolean>("fs_exists", { path });
  }

  async stat(path: string): Promise<FileStats> {
    const { entry, rel, decision } = this.decide(path);
    if (!decision.read) this.denyRead(entry.prefix);
    // Synthetic parent directories present as directories; the mount-derived
    // directory wins over any underlying non-dir file at the same path.
    if (this.hasSyntheticChildren(path)) {
      return { is_file: false, is_dir: true, size: 0, modified_ms: null };
    }
    if (entry.driver_kind === "js") {
      const drv = this.requireAsyncDriver(entry.js_driver_id!, kindString(entry), entry.prefix);
      return drv.stat(rel, {});
    }
    const raw = await this.invokeFn<{ is_dir: boolean }>("fs_stat", { path });
    return { is_file: !raw.is_dir, is_dir: raw.is_dir, size: 0, modified_ms: null };
  }

  async readdir(path: string): Promise<DirEntry[]> {
    const { entry, rel, decision } = this.decide(path);
    if (!decision.read) this.denyRead(entry.prefix);
    const synthetic = this.syntheticChildren(path);
    let underlying: DirEntry[];
    try {
      if (entry.driver_kind === "js") {
        const drv = this.requireAsyncDriver(entry.js_driver_id!, kindString(entry), entry.prefix);
        underlying = await drv.readdir(rel, {});
      } else {
        underlying = await this.invokeFn<DirEntry[]>("fs_readdir", { path });
      }
    } catch (err) {
      // A synthetic parent (e.g. "/assets") has no backing directory in the
      // underlying mount, so readdir there is NotFound. Surface just the
      // synthetic entries. Any other error propagates.
      if (synthetic.length > 0 && isFsNotFoundError(err)) return synthetic;
      throw err;
    }
    if (synthetic.length === 0) return underlying;
    // union(underlying, synthetic) with the mount-derived directories winning
    // over same-named underlying entries.
    const syntheticNames = new Set(synthetic.map((e) => e.name));
    return [...underlying.filter((e) => !syntheticNames.has(e.name)), ...synthetic];
  }

  async writeFile(path: string, content: Uint8Array): Promise<void> {
    const { entry, rel, decision } = this.decide(path);
    if (!decision.write) this.denyWrite(entry.prefix);
    if (decision.requiresApproval) {
      await this.ensureApproved(scopeForPrefix(entry.prefix), path);
    }
    const extMatch = decision.requiresApproval ? EXT_BUNDLE_RE.exec(path) : null;
    if (extMatch) {
      const name = extMatch[1]!;
      const decoded = new TextDecoder().decode(content);
      const hash = await sha256Hex(decoded);
      const caps = parseCapabilityManifest(decoded).capabilities;
      await this.recordExtensionPin(name, hash, caps);
    }
    if (entry.driver_kind === "js") {
      const drv = this.requireAsyncDriver(entry.js_driver_id!, kindString(entry), entry.prefix);
      return drv.writeFile(rel, content, {});
    }
    await this.invokeFn("fs_write_bytes", wrapBinaryInvokeBody(encodeBinaryEnvelope({ path }, content)));
  }

  async mkdir(path: string): Promise<void> {
    const { entry, rel, decision } = this.decide(path);
    if (!decision.write) this.denyWrite(entry.prefix);
    if (decision.requiresApproval) {
      await this.ensureApproved(scopeForPrefix(entry.prefix), path);
    }
    if (entry.driver_kind === "js") {
      const drv = this.requireAsyncDriver(entry.js_driver_id!, kindString(entry), entry.prefix);
      return drv.mkdir(rel, {});
    }
    await this.invokeFn("fs_mkdir", { path });
  }

  private decide(path: string) {
    const { entry, rel } = matchMount(path, this.snapshot);
    return { entry, rel, decision: layer2FromEntry(entry) };
  }

  /**
   * Immediate child-mount segments under `path` that this layer's policy is
   * allowed to see, rendered as directory entries. Empty when `path` is not a
   * strict parent of any allowed mount. Filtered by driver kind so deny-list
   * mounts (e.g. js:opfs) never leak their existence to the agent's tools.
   */
  private syntheticChildren(path: string): DirEntry[] {
    const children = this.snapshot.child_mounts[normalizePath(path)];
    if (!children) return [];
    const out: DirEntry[] = [];
    for (const [segment, kind] of children) {
      if (this.policy.allows(kind)) {
        out.push({ name: segment, is_file: false, is_dir: true, size: 0 });
      }
    }
    return out;
  }

  private hasSyntheticChildren(path: string): boolean {
    const children = this.snapshot.child_mounts[normalizePath(path)];
    if (!children) return false;
    return children.some(([, kind]) => this.policy.allows(kind));
  }

  private denyRead(prefix: string): never {
    throw new Error(
      `path under mount '${prefix}' is not readable by the agent file tools (denied by layer-2 policy)`,
    );
  }

  private denyWrite(prefix: string): never {
    throw new Error(
      `path under mount '${prefix}' is not writable by the agent file tools (denied by layer-2 policy)`,
    );
  }

  private requireAsyncDriver(id: string, kind: string, prefix: string) {
    const drv = this.jsDrivers.getAsync(id);
    if (!drv) {
      throw new Error(
        `path under mount '${prefix}' (kind ${kind}) cannot be served by the agent file tools: no async impl registered for ${id}`,
      );
    }
    return drv;
  }
}

function kindString(entry: { driver_kind: string; js_driver_id?: string }): string {
  return entry.driver_kind === "js" ? `js:${entry.js_driver_id}` : entry.driver_kind;
}

function scopeForPrefix(prefix: string): string {
  if (prefix.startsWith("/home/user/.pi/settings")) return "write_settings";
  return "write_extensions";
}
