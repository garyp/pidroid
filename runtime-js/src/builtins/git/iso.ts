// What isomorphic-git is given in place of its own reading and writing of packs, so that it runs on a repository of any
// size: an `http` client that stores a fetched pack itself, a file system that holds back what would not fit in memory,
// and the objects its patches read (build-config.json `patches`), which they find as `objects` beside `promises`.
import type { Context } from "@earendil-works/chord/context";
import type { ExecutionEnv } from "@earendil-works/pi-durable/env";
import type { NodeFsPromises } from "pidroid:files";
import { PackError } from "./entries.ts";
import { must, TooLarge } from "./files.ts";
import type { GitHttpRequest, GitHttpResponse } from "./http.ts";
import { largeJob, Pace, WAITING } from "./pace.ts";
import type { Progress } from "./receive.ts";

/** The most files an index lists, or a commit has, for a command that loads all of them. */
export const MAX_INDEX_FILES = 10_000;
/**
 * The most bytes of such an index: 250 for each file, of which 62 are not its path. isomorphic-git's work on an index
 * grows with its paths too: 10,000 files with paths of 250 bytes stop the runtime, and of 160 do not.
 */
export const MAX_INDEX_BYTES = 2_500_000;
/**
 * The most files and folders directly in one folder of such a commit. isomorphic-git holds and sorts all of them at
 * once. It walks them in parts (build-config.json `patches`), and with a slow phone's CPU slice 4,000 work.
 */
export const MAX_FOLDER_ENTRIES = 3_000;
/** Something isomorphic-git would not have memory or time for. `index.ts` adds the command it was asked for. */
export class TooLargeForIso extends TooLarge {}
export const TOO_MANY_FILES = "This repository has more than 10,000 files.";
/** `folder` is the path of the folder in the repository, empty for the top one. */
export const folderTooLarge = (folder: string): string => `${folder === "" ? "The top folder of this repository" : `The folder ${folder}`} has more than 3,000 files.`;
export const PATHS_TOO_LONG = "The paths of this repository's files take more than 2.5 MB.";
/** The most bytes a server sends before a pack. A fetch from a very large repository has about 50 for each shallow commit. */
const MAX_LINES = 8_000_000;

export interface GitHttp {
  request(req: GitHttpRequest): Promise<GitHttpResponse>;
}

const decoder = new TextDecoder();

/** Splits a server's answer into git's packet lines (https://git-scm.com/docs/gitprotocol-common), a long one in pieces. */
class PacketReader {
  private buf: Uint8Array = new Uint8Array(0);
  private at = 0;
  private count = 0;
  constructor(
    private readonly body: AsyncIterator<Uint8Array>,
    private readonly pace: Pace,
  ) {}

  private async more(): Promise<boolean> {
    const { done, value } = await this.body.next();
    if (done) return false;
    const left = this.buf.subarray(this.at);
    this.at = 0;
    if (left.length === 0) this.buf = value;
    else {
      this.buf = new Uint8Array(left.length + value.length);
      this.buf.set(left);
      this.buf.set(value, left.length);
    }
    return true;
  }

  /** The length of the next line's data; `null` for a flush, `undefined` at the end. */
  async length(): Promise<number | null | undefined> {
    // One piece of an answer can hold tens of thousands of short lines.
    if ((++this.count & 255) === 0 && this.pace.due()) await this.pace.pause();
    while (this.buf.length - this.at < 4) {
      if (await this.more()) continue;
      if (this.buf.length > this.at) throw new PackError("the server's answer is cut off");
      return undefined;
    }
    const digits = decoder.decode(this.buf.subarray(this.at, this.at + 4));
    this.at += 4;
    const n = /^[0-9a-f]{4}$/i.test(digits) ? Number.parseInt(digits, 16) : -1;
    if (n === 0) return null;
    if (n < 4 || n > 65520) throw new PackError("the server's answer is not git's");
    return n - 4;
  }

  /** The next `n` bytes. */
  async take(n: number): Promise<Uint8Array> {
    while (this.buf.length - this.at < n) if (!(await this.more())) throw new PackError("the server's answer is cut off");
    this.at += n;
    return this.buf.subarray(this.at - n, this.at);
  }

  /** Some of the next `n` bytes, at least one. */
  async some(n: number): Promise<Uint8Array> {
    while (this.buf.length === this.at) if (!(await this.more())) throw new PackError("the server's answer is cut off");
    const b = this.buf.subarray(this.at, this.at + n);
    this.at += b.length;
    return b;
  }
}

/** The side bands an answer is sent in (https://git-scm.com/docs/gitprotocol-pack). */
const PACK_BAND = 1;
const PROGRESS_BAND = 2;
const ERROR_BAND = 3;

/** An answer to `git-upload-pack`: the lines before the pack, then the pack. */
class UploadPackAnswer {
  /** The lines that say what is shallow and what is common, as they were sent. */
  lines: Uint8Array = new Uint8Array(0);
  private used = 0;
  private readonly reader: PacketReader;
  /** What is left of the line of the pack being read. */
  private left = 0;
  private text = "";
  constructor(
    body: AsyncIterator<Uint8Array>,
    private readonly report: Progress,
    pace: Pace,
  ) {
    this.reader = new PacketReader(body, pace);
  }

  /** Reads up to the pack. */
  async head(): Promise<void> {
    for (let size = 0; this.left === 0; ) {
      const n = await this.reader.length();
      if (n === undefined) throw new PackError("the server's answer is cut off");
      size += 4 + (n ?? 0);
      if (size > MAX_LINES) throw new TooLarge("The server sent more than 8 MB before the files. Try again, or clone with another depth.");
      if (n === null || n === 0) continue;
      const first = (await this.reader.take(1))[0];
      if (first <= ERROR_BAND) {
        await this.band(first, n - 1);
        continue;
      }
      const rest = await this.reader.take(n - 1);
      const line = this.add(n);
      line[0] = first;
      line.set(rest, 1);
      const text = decoder.decode(line);
      if (text.startsWith("ERR ")) throw new Error(`The server refused: ${text.slice(4).trim()}`);
      // isomorphic-git makes an object of each of these but the last, so they have to be as long as they say.
      if (!/^((shallow|unshallow|ACK) [0-9a-f]{40}|NAK)\b/.test(text)) throw new PackError("the server's answer is not git's");
    }
    this.lines = this.lines.subarray(0, this.used);
  }

  /** The place for the `n` bytes of a line in `lines`, after its length. */
  private add(n: number): Uint8Array {
    const at = this.used + 4;
    this.used = at + n;
    if (this.used > this.lines.length) {
      const longer = new Uint8Array(Math.max(4096, this.used * 2));
      longer.set(this.lines);
      this.lines = longer;
    }
    this.lines.set(new TextEncoder().encode((n + 4).toString(16).padStart(4, "0")), at - 4);
    return this.lines.subarray(at, this.used);
  }

  private async band(band: number, n: number): Promise<void> {
    if (band === PACK_BAND) {
      this.left = n;
      return;
    }
    const text = decoder.decode(await this.reader.take(n));
    if (band === ERROR_BAND) throw new Error(`The server stopped: ${text.trim()}`);
    if (band === PROGRESS_BAND) this.progress(text);
  }

  /** Reports the counts the server tells of: "Counting objects:  50% (1/2)". */
  private progress(text: string): void {
    const lines = (this.text + text).split(/[\r\n]/);
    this.text = (lines.pop() as string).slice(-1000);
    for (const line of lines) {
      const m = /^([^:]+):.*\((\d+)\/(\d+)\)/.exec(line);
      if (m !== null) this.report(m[1].trim(), Number(m[2]), Number(m[3]));
    }
  }

  /** The bytes of the pack, up to the flush that ends it. */
  async *pack(): AsyncGenerator<Uint8Array> {
    for (;;) {
      while (this.left > 0) {
        const b = await this.reader.some(this.left);
        this.left -= b.length;
        yield b;
      }
      const n = await this.reader.length();
      if (n === null || n === undefined) return;
      if (n > 0) await this.band((await this.reader.take(1))[0], n - 1);
    }
  }
}

/**
 * `http`, with the pack of a fetch given to `receive` as it arrives. isomorphic-git gets the answer's other lines and no
 * pack, and only once `receive` has stored it. It moves the refs and the shallow boundary after that, so a fetch that
 * stops at any point leaves none that name a missing object. A fetch waits, before it asks the server, for any other
 * large job.
 */
export function uploadPackHttp(http: GitHttp, receive: (pack: AsyncIterator<Uint8Array>) => Promise<unknown>, report: Progress, signal: AbortSignal): GitHttp {
  return {
    request(req) {
      if (req.method !== "POST" || !new URL(req.url).pathname.endsWith("/git-upload-pack")) return http.request(req);
      return largeJob(signal, async () => {
        const res = await http.request(req);
        if (res.statusCode !== 200) return res;
        try {
          const answer = new UploadPackAnswer(res.body, report, new Pace(signal));
          await answer.head();
          await receive(answer.pack());
          return { ...res, body: given(answer.lines) };
        } finally {
          await res.body.return?.();
        }
      }, () => report(WAITING, 0));
    },
  };
}

async function* given(b: Uint8Array): AsyncGenerator<Uint8Array> {
  if (b.length > 0) yield b;
}

/** How many bytes of file writes may wait before nothing more is read. */
const MAX_WAITING_WRITES = 8 << 20;

/** The file writes under way, so that a checkout of many files does not read them all before it has written any. */
export class Writes {
  private bytes = 0;
  private readonly waiting: (() => void)[] = [];

  async during<T>(bytes: number, write: () => Promise<T>): Promise<T> {
    this.bytes += bytes;
    try {
      return await write();
    } finally {
      this.bytes -= bytes;
      if (this.bytes <= MAX_WAITING_WRITES) for (const go of this.waiting.splice(0)) go();
    }
  }

  /** Settles when there is room for what is read next; `undefined` when there is now. */
  room(): Promise<void> | undefined {
    if (this.bytes <= MAX_WAITING_WRITES) return undefined;
    return new Promise<void>(resolve => this.waiting.push(resolve)).then(() => this.room());
  }
}

/**
 * Refuses the index of `gitdir` when it lists more than `MAX_INDEX_FILES` or is very large. Only its header is read.
 * `false` when there is no index.
 */
export async function checkIndex(env: ExecutionEnv, context: Context, gitdir: string): Promise<boolean> {
  const opened = await env.openBinaryReader(`${gitdir}/index`, undefined, context);
  if (!opened.ok && opened.error.code === "not_found") return false;
  const reader = must(opened);
  try {
    const b = must(await reader.read(0, 12, context));
    if (b.length === 12 && new DataView(b.buffer, b.byteOffset, 12).getUint32(8) > MAX_INDEX_FILES) throw new TooLargeForIso(TOO_MANY_FILES);
    if (must(await reader.info(context)).size > MAX_INDEX_BYTES) throw new TooLargeForIso(PATHS_TOO_LONG);
    return true;
  } finally {
    await reader.close(context);
  }
}

/**
 * The largest file isomorphic-git is given. It holds a file's content several times over, to hash, compress or merge it,
 * and memory that runs out restarts the runtime.
 */
const MAX_FILE = 32 << 20;

/**
 * `fs` for a command on `gitdir`. One that loads the index gets none that `checkIndex` refuses, and files are read only
 * while `writes` has room.
 */
export function guardedFs(fs: NodeFsPromises, env: ExecutionEnv, context: Context, gitdir: string, writes: Writes): NodeFsPromises {
  const index = `${gitdir}/index`;
  return {
    ...fs,
    async readFile(path, options) {
      if (path === index) await checkIndex(env, context, gitdir);
      await writes.room();
      // What is not there or cannot be read is `readFile`'s to tell.
      const info = await env.fileInfo(path, context);
      if (info.ok && info.value.size > MAX_FILE) throw new TooLarge(`${path} is over ${MAX_FILE >> 20} MB, too large for this git command in PiDroid.`);
      return fs.readFile(path, options);
    },
    writeFile(path, data, options) {
      return writes.during(data.length, () => fs.writeFile(path, data, options));
    },
  };
}

/** `fs` where the config of `gitdir` also has `user`, for a command that takes its identity from there only. */
export function withUser(fs: NodeFsPromises, gitdir: string, user: { name: string; email?: string }): NodeFsPromises {
  const path = `${gitdir}/config`;
  const section = `\n[user]\n${Object.entries(user).map(([key, value]) => `\t${key} = ${value}\n`).join("")}`;
  return {
    ...fs,
    readFile: async (p, options) => (p === path ? `${await fs.readFile(p, options)}${section}` : fs.readFile(p, options)),
    writeFile: (p, data, options) => (p === path ? Promise.reject(new Error("This command does not write the config.")) : fs.writeFile(p, data, options)),
  };
}

/** `fs` with `index` as the index of `gitdir`, for a command that only reads it. */
export function withIndex(fs: NodeFsPromises, gitdir: string, index: Uint8Array): NodeFsPromises {
  const path = `${gitdir}/index`;
  return {
    ...fs,
    readFile: (p, options) => (p === path ? Promise.resolve(index.slice()) : fs.readFile(p, options)),
    writeFile: (p, data, options) => (p === path ? Promise.reject(new Error("This command does not write the index.")) : fs.writeFile(p, data, options)),
  };
}
