// src/agent/fs-drivers/memfs.ts
//
// JsFsDriver (async) implementation backed by MemFsRoot.
// State is per-process: each ctx.processId gets its own MemFsRoot tree.
// Used for the /tmp mount (WASI-only, non-persistent).

import type { JsFsDriver } from "../mount/js-driver";
import type { Capabilities, DirEntry, FileStats, FsCallContext } from "../mount/types";
import { MemFsRoot } from "../wasi-fs-memfs";
import type { MemFsFile } from "../wasi-fs-memfs";

export class MemFsDriver implements JsFsDriver {
  readonly kind = "js:memfs";
  readonly capabilities: Capabilities = { readable: true, writable: true };

  private readonly states = new Map<number, MemFsRoot>();

  private getState(ctx: FsCallContext): MemFsRoot {
    if (ctx.processId == null) {
      throw new Error("MemFS only addressable from WASI processes (ctx.processId missing)");
    }
    let state = this.states.get(ctx.processId);
    if (!state) {
      state = new MemFsRoot();
      this.states.set(ctx.processId, state);
    }
    return state;
  }

  evictProcess(processId: number): void {
    this.states.delete(processId);
  }

  async readFile(rel: string, ctx: FsCallContext): Promise<Uint8Array> {
    const state = this.getState(ctx);
    const absPath = rel ? "/" + rel : "/";
    const entry = state.resolve(absPath);
    if (!entry) throw new Error(`ENOENT: ${absPath}`);
    if (entry.kind !== "file") throw new Error(`EISDIR: ${absPath}`);
    return (entry as MemFsFile).contents;
  }

  async writeFile(rel: string, content: Uint8Array, ctx: FsCallContext): Promise<void> {
    const state = this.getState(ctx);
    const absPath = rel ? "/" + rel : "/";
    const entry = state.create(absPath, "file");
    (entry as MemFsFile).contents = content;
    (entry as MemFsFile).mtimeMs = Date.now();
  }

  async exists(rel: string, ctx: FsCallContext): Promise<boolean> {
    const state = this.getState(ctx);
    return state.resolve(rel ? "/" + rel : "/") !== undefined;
  }

  async stat(rel: string, ctx: FsCallContext): Promise<FileStats> {
    const state = this.getState(ctx);
    const absPath = rel ? "/" + rel : "/";
    const entry = state.resolve(absPath);
    if (!entry) throw new Error(`ENOENT: ${absPath}`);
    return {
      is_file: entry.kind === "file",
      is_dir: entry.kind === "dir",
      size: entry.kind === "file" ? (entry as MemFsFile).contents.byteLength : 0,
      modified_ms: entry.mtimeMs,
    };
  }

  async readdir(rel: string, ctx: FsCallContext): Promise<DirEntry[]> {
    const state = this.getState(ctx);
    const absPath = rel ? "/" + rel : "/";
    const items = state.list(absPath);
    return items.map(([name, entry]) => ({
      name,
      is_file: entry.kind === "file",
      is_dir: entry.kind === "dir",
      size: entry.kind === "file" ? (entry as MemFsFile).contents.byteLength : 0,
    }));
  }

  async mkdir(rel: string, ctx: FsCallContext): Promise<void> {
    const state = this.getState(ctx);
    state.create(rel ? "/" + rel : "/", "dir");
  }

  async unlink(rel: string, ctx: FsCallContext): Promise<void> {
    const state = this.getState(ctx);
    state.remove(rel ? "/" + rel : "/");
  }
}
