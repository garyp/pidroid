// src/agent/mount/layer-dispatcher.ts
//
// Per-layer worker-side fs dispatcher. Consults the snapshot, applies the
// per-mount layer-2 policy (layer2FromEntry), then either dispatches locally
// to a JS driver or invokes Rust's fs commands (which dispatch via Rust's own
// registry). Writes that require approval call `ensureApproved` before
// dispatch; Rust (non-js) mounts never trigger worker-side approval — Rust
// enforces its own approval in fs_bridge.rs.

import type { invoke as TauriInvoke } from "@tauri-apps/api/core";
import { matchMount } from "./path";
import type { MountSnapshot, DirEntry, FileStats } from "./types";
import { layer2FromEntry } from "./layer-policy";
import type { JsDriverRegistry } from "./js-driver-registry";
import { encodeBinaryEnvelope, invokeResultToBytes, wrapBinaryInvokeBody } from "../../lib/binary-envelope";
import { sha256Hex } from "../extension-hash";
import { parseCapabilityManifest } from "../extension-capabilities";

const EXT_BUNDLE_RE = /^\/home\/user\/\.pi\/resources\/extensions\/([^/]+)\.js$/;

export class LayerDispatcher {
  constructor(
    private snapshot: MountSnapshot,
    private jsDrivers: JsDriverRegistry,
    private invokeFn: typeof TauriInvoke,
    private ensureApproved: (action: string, target: string, capabilities?: string[]) => Promise<void>,
    private recordExtensionPin: (name: string, hash: string, capabilities: string[]) => Promise<void> = async () => {},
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
    if (entry.driver_kind === "js") {
      const drv = this.requireAsyncDriver(entry.js_driver_id!, kindString(entry), entry.prefix);
      return drv.exists(rel, {});
    }
    return this.invokeFn<boolean>("fs_exists", { path });
  }

  async stat(path: string): Promise<FileStats> {
    const { entry, rel, decision } = this.decide(path);
    if (!decision.read) this.denyRead(entry.prefix);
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
    if (entry.driver_kind === "js") {
      const drv = this.requireAsyncDriver(entry.js_driver_id!, kindString(entry), entry.prefix);
      return drv.readdir(rel, {});
    }
    return this.invokeFn<DirEntry[]>("fs_readdir", { path });
  }

  async writeFile(path: string, content: Uint8Array): Promise<void> {
    const { entry, rel, decision } = this.decide(path);
    if (!decision.write) this.denyWrite(entry.prefix);

    // Parse the manifest up front (from bytes we already hold) so the approval
    // sheet can show the requested capabilities. Parsing is not a trust
    // decision — the pin below is still recorded only AFTER approval.
    const extMatch = decision.requiresApproval ? EXT_BUNDLE_RE.exec(path) : null;
    let extInfo: { name: string; hash: string; caps: string[] } | null = null;
    if (extMatch) {
      const decoded = new TextDecoder().decode(content);
      extInfo = {
        name: extMatch[1]!,
        hash: await sha256Hex(decoded),
        caps: parseCapabilityManifest(decoded).capabilities,
      };
    }

    if (decision.requiresApproval) {
      await this.ensureApproved(scopeForPrefix(entry.prefix), path, extInfo?.caps);
    }
    if (extInfo) {
      await this.recordExtensionPin(extInfo.name, extInfo.hash, extInfo.caps);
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
