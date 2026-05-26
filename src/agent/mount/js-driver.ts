// src/agent/mount/js-driver.ts
import type { Capabilities, DirEntry, FileStats, FsCallContext } from "./types";

/**
 * Async JS driver — serves layer 2 (read-tool) and layer 3 (WASI).
 */
export interface JsFsDriver {
  readonly kind: string;
  readonly capabilities: Capabilities;
  readFile(rel: string, ctx: FsCallContext): Promise<Uint8Array>;
  writeFile(rel: string, content: Uint8Array, ctx: FsCallContext): Promise<void>;
  exists(rel: string, ctx: FsCallContext): Promise<boolean>;
  stat(rel: string, ctx: FsCallContext): Promise<FileStats>;
  readdir(rel: string, ctx: FsCallContext): Promise<DirEntry[]>;
  mkdir(rel: string, ctx: FsCallContext): Promise<void>;
  unlink(rel: string, ctx: FsCallContext): Promise<void>;
}

/**
 * Sync JS driver — serves layer 1 (pi-coding-agent's internal node:fs).
 * A driver may implement either or both. Plan A does not yet use sync drivers
 * via the dispatcher; this interface lands for completeness so Plan B can
 * extract OpfsDriver from src/stubs/node-fs.ts and have it implement this.
 */
export interface JsFsDriverSync {
  readonly kind: string;
  readonly capabilities: Capabilities;
  readFileSync(rel: string, ctx: FsCallContext): Uint8Array;
  writeFileSync(rel: string, content: Uint8Array, ctx: FsCallContext): void;
  existsSync(rel: string, ctx: FsCallContext): boolean;
  statSync(rel: string, ctx: FsCallContext): FileStats;
  readdirSync(rel: string, ctx: FsCallContext): DirEntry[];
  mkdirSync(rel: string, ctx: FsCallContext): void;
  unlinkSync(rel: string, ctx: FsCallContext): void;
}
