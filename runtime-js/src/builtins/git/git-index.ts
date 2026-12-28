// The index of a repository (https://git-scm.com/docs/index-format), read and written as a stream, so that its size does
// not matter.
import { withoutAbortSignal, type Context } from "@earendil-works/chord/context";
import type { ExecutionEnv } from "@earendil-works/pi-durable/env";
import { Hasher } from "pidroid:bytes";
import { isShared, must, Output } from "./files.ts";

/** The bytes of an entry before its path, without the extended flags. */
export const ENTRY_HEAD = 62;
/** Flags of an entry: more flags follow it. */
export const EXTENDED = 0x4000;
/** Extended flags: the file is not in the work tree, and nothing is missing. */
export const SKIP_WORKTREE = 0x4000;
const SHARED_TOO_LARGE = "This repository's index is over 32 MB, too large for a folder in /shared. Clone it into /files.";

/** What the index says of a file. */
export interface EntryData {
  mode: number;
  /** The file's size and time when it was last seen to be as stored; 0 when it has to be read to know. */
  size: number;
  mtimeMs: number;
  /** Not in the work tree. */
  skip?: boolean;
}

/** The bytes an entry with a path of `path` bytes takes: a multiple of 8, with at least one zero byte at its end. */
const entrySize = (path: number, skip: boolean): number => Math.ceil((ENTRY_HEAD + (skip ? 2 : 0) + path + 1) / 8) * 8;

/**
 * Writes an entry for `path` at `b[at]`, where all is zero, and gives where it ends. Its other numbers are those the
 * file layer's `stat` gives (`envFs`), so isomorphic-git finds the file unchanged.
 */
export function encodeEntry(b: Uint8Array, v: DataView, at: number, path: Uint8Array, { mode, size, mtimeMs, skip = false }: EntryData, oid: Uint8Array, oidAt = 0): number {
  const { seconds, nanos } = split(mtimeMs);
  v.setUint32(at, seconds);
  v.setUint32(at + 4, nanos);
  v.setUint32(at + 8, seconds);
  v.setUint32(at + 12, nanos);
  v.setUint32(at + 16, 1);
  v.setUint32(at + 24, mode);
  v.setUint32(at + 28, 1);
  v.setUint32(at + 32, 1);
  v.setUint32(at + 36, size);
  for (let i = 0; i < 20; i++) b[at + 40 + i] = oid[oidAt + i];
  v.setUint16(at + 60, Math.min(path.length, 0xfff) | (skip ? EXTENDED : 0));
  if (skip) v.setUint16(at + 62, SKIP_WORKTREE);
  b.set(path, at + ENTRY_HEAD + (skip ? 2 : 0));
  return at + entrySize(path.length, skip);
}

const BUFFER = 128 << 10;

/**
 * A new index of `count` entries, which come in the order of their paths' bytes. It is made as `index.lock`, and
 * `finish` puts it in the place of the index. Turns on the repository keep PiDroid's own commands apart (`repoTurns`), so
 * a lock that is there was left by an app that was killed, and is replaced.
 */
export class NewIndex {
  private readonly out: Output;
  private readonly sum = new Hasher("SHA-1");
  private buf = new Uint8Array(BUFFER);
  private view = new DataView(this.buf.buffer);
  private n = 0;

  /** `extended` is whether an entry may have extended flags. */
  constructor(
    private readonly env: ExecutionEnv,
    private readonly context: Context,
    private readonly gitdir: string,
    count: number,
    extended: boolean,
  ) {
    this.out = new Output(env, `${gitdir}/index.lock`, context, SHARED_TOO_LARGE);
    this.view.setUint32(0, 0x44495243);
    this.view.setUint32(4, extended ? 3 : 2);
    this.view.setUint32(8, count);
    this.n = 12;
  }

  /** Adds an entry. Settled work gives `undefined`. */
  entry(path: Uint8Array, data: EntryData, oid: Uint8Array, oidAt = 0): Promise<void> | undefined {
    const size = entrySize(path.length, data.skip === true);
    if (size > BUFFER) throw new Error("A file's path is too long.");
    const full = size > BUFFER - this.n ? this.flush() : undefined;
    this.n = encodeEntry(this.buf, this.view, this.n, path, data, oid, oidAt);
    return full;
  }

  /** Adds entries as they are stored. */
  async raw(b: Uint8Array): Promise<void> {
    await this.flush();
    this.sum.update(b);
    await this.out.add(b);
  }

  private flush(): Promise<void> | undefined {
    const b = this.buf.subarray(0, this.n);
    this.sum.update(b);
    // `add` may still be copying it when this returns, so the next entries go to a new buffer.
    const added = this.out.add(b);
    this.buf = new Uint8Array(BUFFER);
    this.view = new DataView(this.buf.buffer);
    this.n = 0;
    return added;
  }

  async finish(): Promise<void> {
    await this.flush();
    await this.out.add(this.sum.finish());
    const { env, context, gitdir } = this;
    await this.out.finish(`${gitdir}/index`);
    if (!isShared(gitdir)) must(await env.renameFile(`${gitdir}/index.lock`, `${gitdir}/index`, context));
  }

  /** Removes what was written, even after Stop. */
  async abandon(): Promise<void> {
    if (!isShared(this.gitdir)) await this.env.remove(`${this.gitdir}/index.lock`, { force: true }, withoutAbortSignal(this.context));
  }
}

/** The time `ms` as the seconds and nanoseconds of an index. */
export function split(ms: number): { seconds: number; nanos: number } {
  const seconds = Math.floor(ms / 1000);
  return { seconds, nanos: Math.floor((ms - seconds * 1000) * 1e6) };
}
