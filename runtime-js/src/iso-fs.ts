// The `fs` object isomorphic-git runs on (https://isomorphic-git.org/docs/en/fs), backed by a Pi Durable
// `ExecutionEnv`. Only the promise API is provided; isomorphic-git detects `promises` and uses it.
//
// `ExecutionEnv` has no symlinks, modes or inode numbers. A file reports mode 0, which isomorphic-git reads as "this
// file system cannot tell the mode" (`_modeUnknown` and `GitIndex.insert` in isomorphic-git 1.46.0): it then compares
// files by content alone and a file staged as executable (100755) keeps that mode when it is added again, as git does
// with `core.filemode` false. A directory reports 40000. `lstat` is `stat`, and `chmod` does nothing. Symbolic links
// are handled as git does with `core.symlinks` false: `symlink` writes a plain file whose text is the link's target, and
// `readlink` rejects with `ENOTSUP` (isomorphic-git's `FileSystem` wrapper treats that as "not a symlink"). A path
// staged as a symlink (120000) loses that mode when isomorphic-git adds it again, so whoever adds restores it after
// `add`.
//
// Errors carry the POSIX `code` isomorphic-git branches on (`ENOENT` to create missing parents or treat a path as
// absent, `EEXIST` and `ENOTEMPTY` to continue). `ExecutionEnv`'s `FileErrorCode` has no equivalent of the last two,
// so `mkdir` and `rmdir` check for them first. It has none for a full disk either, which is `ENOSPC` here.
import type { Context } from "@earendil-works/chord/context";
import type { ExecutionEnv, FileError, FileInfo, Result } from "@earendil-works/pi-durable/env";
import type { OpenFlag, VfsExecutionEnv } from "./vfs-env.ts";
import { openFile, type OpenFile } from "./open-file.ts";

/** An `Error` with a POSIX `code`, as Node's `fs` raises. */
export class FsError extends Error {
  code: string;
  path?: string;
  constructor(code: string, message: string, path?: string) {
    super(`${code}: ${message}`);
    this.name = "FsError";
    this.code = code;
    this.path = path;
  }
}

const CODES: Record<FileError["code"], string> = {
  aborted: "ABORT_ERR",
  not_found: "ENOENT",
  permission_denied: "EACCES",
  not_directory: "ENOTDIR",
  is_directory: "EISDIR",
  invalid: "EINVAL",
  not_supported: "ENOTSUP",
  unknown: "EIO",
};

function fail(error: FileError, path: string): FsError {
  // Durable has no code for a full disk; it is told by the message's ending (`extensions.md`).
  if (error.code === "unknown" && error.message.endsWith("your phone's storage is full")) {
    // A file in /shared that may be damaged: the message says where its new content is.
    const what = error.message.includes(": it may be damaged,") ? error.message : `Could not write ${path}: your phone's storage is full`;
    const full = new FsError("ENOSPC", "", path);
    full.message = `Your phone's storage is full. ${what}`;
    return full;
  }
  return new FsError(CODES[error.code] ?? "EIO", error.message, path);
}

function value<T>(result: Result<T, FileError>, path: string): T {
  if (!result.ok) throw fail(result.error, path);
  return result.value;
}

/** The fields of Node's `fs.Stats` that isomorphic-git reads. */
export interface Stats {
  type: "file" | "dir";
  mode: number;
  size: number;
  ino: number;
  mtimeMs: number;
  ctimeMs: number;
  uid: number;
  gid: number;
  dev: number;
  isFile(): boolean;
  isDirectory(): boolean;
  isSymbolicLink(): boolean;
}

function toStats(info: FileInfo): Stats {
  const dir = info.kind === "directory";
  return {
    type: dir ? "dir" : "file",
    mode: dir ? 0o40000 : 0,
    size: dir ? 0 : info.size,
    ino: 0,
    mtimeMs: info.mtimeMs,
    ctimeMs: info.mtimeMs,
    uid: 1,
    gid: 1,
    dev: 1,
    isFile: () => !dir,
    isDirectory: () => dir,
    isSymbolicLink: () => false,
  };
}

/**
 * Turns to read a file: at most `max` reads at once, the rest wait in order. The file system allows a limited number
 * of open readers (256, shared with watches), and isomorphic-git reads all the files it compares at once. A read that
 * never settles keeps its turn, so callers that must not wait on each other take turns from separate instances.
 */
export class ReadSlots {
  private taken = 0;
  private readonly waiting = new Set<() => void>();

  constructor(private readonly max: number) {}

  /** Runs `read` in a turn; a call still waiting for one when `signal` aborts rejects with `ABORT_ERR`. */
  async run<T>(signal: AbortSignal | undefined, path: string, read: () => Promise<T>): Promise<T> {
    if (this.taken < this.max) this.taken++;
    else await this.wait(signal, path);
    try {
      return await read();
    } finally {
      // The turn passes to the next in line, if any.
      const [next] = this.waiting;
      if (next) {
        this.waiting.delete(next);
        next();
      } else this.taken--;
    }
  }

  private wait(signal: AbortSignal | undefined, path: string): Promise<void> {
    return new Promise((resolve, reject) => {
      const cancelled = () => new FsError("ABORT_ERR", "aborted", path);
      if (signal?.aborted) return reject(cancelled());
      const turn = () => {
        signal?.removeEventListener("abort", abort);
        resolve();
      };
      const abort = () => {
        this.waiting.delete(turn);
        reject(cancelled());
      };
      signal?.addEventListener("abort", abort, { once: true });
      this.waiting.add(turn);
    });
  }
}

/**
 * Places for open `FileHandle`s: at most `max` at once. One more is refused with `EMFILE` and does not wait, as in Node:
 * code that holds them all and opens another would wait for itself.
 */
export class OpenFiles {
  private taken = 0;

  constructor(
    private readonly max: number,
    private readonly within?: OpenFiles,
  ) {}

  /** Takes a place and gives what frees it, once. */
  take(path: string): () => void {
    if (this.taken >= this.max) throw new FsError("EMFILE", `too many open files (at most ${this.max}): close some first`, path);
    const free = this.within?.take(path);
    this.taken++;
    let held = true;
    return () => {
      if (!held) return;
      held = false;
      this.taken--;
      free?.();
    };
  }
}

/** The core's own reads and handles. `pidroid:files` brings its own turns, so no extension can hold these. */
const coreReads = new ReadSlots(64);
const coreHandles = new OpenFiles(16);

const FLAGS: readonly string[] = ["r", "r+", "w", "wx", "a"] satisfies OpenFlag[];

/** Frees the place of a handle that was collected without `close`. */
const leakedPlaces = new FinalizationRegistry<() => void>(free => free());

/** A length of 0 to 2^53 - 1, or the `RangeError` Node gives. */
function inRange(name: string, n: number, max: number): number {
  if (Number.isSafeInteger(n) && n >= 0 && n <= max) return n;
  throw Object.assign(new RangeError(`The value of "${name}" is out of range. It must be >= 0 && <= ${max}. Received ${n}`), { code: "ERR_OUT_OF_RANGE" });
}

/** Node's `FileHandle`, over a file that takes reads and writes at an offset. */
class EnvFileHandle implements FileHandle {
  /** Where a read or write without a position goes. */
  private position = 0;
  private closing: Promise<void> | undefined;
  /** Calls that have not settled: `close` waits for them. */
  private readonly running = new Set<Promise<unknown>>();
  /** The first write that failed. */
  private failed: FsError | undefined;

  constructor(
    private readonly file: OpenFile,
    private readonly path: string,
    private readonly flag: OpenFlag,
    private readonly context: Context,
    private readonly free: () => void,
  ) {
    leakedPlaces.register(this, free, this);
  }

  private run<T>(can: boolean, call: () => Promise<T>): Promise<T> {
    if (this.closing || !can) return Promise.reject(new FsError("EBADF", this.closing ? "the file is closed" : `the file is not open for this (flag ${this.flag})`, this.path));
    const done = call();
    this.running.add(done);
    const settled = () => this.running.delete(done);
    done.then(settled, settled);
    return done;
  }

  async read(buffer: Uint8Array, offset = 0, length = buffer.byteLength - offset, position: number | null = null) {
    // Node checks the buffer's range only for a read of some bytes.
    if (length !== 0) {
      inRange("offset", offset, buffer.byteLength);
      inRange("length", length, buffer.byteLength - offset);
    }
    return this.run(this.flag === "r" || this.flag === "r+", async () => {
      let at = position ?? this.position;
      let bytesRead = 0;
      while (bytesRead < length) {
        const got = value(await this.file.read(at, length - bytesRead, this.context), this.path);
        if (got.length === 0) break;
        buffer.set(got, offset + bytesRead);
        bytesRead += got.length;
        at += got.length;
      }
      if (position === null) this.position = at;
      return { bytesRead, buffer };
    });
  }

  async write(buffer: Uint8Array, offset = 0, length = buffer.byteLength - offset, position: number | null = null) {
    inRange("offset", offset, buffer.byteLength);
    inRange("length", length, buffer.byteLength - offset);
    return this.run(this.flag !== "r", async () => {
      const at = position ?? this.position;
      const done = await this.file.write(at, buffer.subarray(offset, offset + length), this.context);
      if (!done.ok) throw (this.failed ??= fail(done.error, this.path));
      if (position === null) this.position = at + length;
      return { bytesWritten: length, buffer };
    });
  }

  stat(): Promise<Stats> {
    return this.run(true, async () => toStats(value(await this.file.info(this.context), this.path)));
  }

  close(): Promise<void> {
    const first = this.closing === undefined;
    this.closing ??= this.end();
    // As in Node, closing again is no error, whatever the first close gave.
    return first ? this.closing : this.closing.catch(() => {});
  }

  private async end(): Promise<void> {
    await Promise.allSettled([...this.running]);
    try {
      const stopped = this.context.abortSignal?.aborted ? new FsError("ABORT_ERR", "aborted", this.path) : undefined;
      const spoiled = this.file.staged ? (this.failed ?? stopped) : undefined;
      const done = await this.file.close(spoiled === undefined, this.context);
      if (spoiled) throw spoiled;
      value(done, this.path);
    } finally {
      leakedPlaces.unregister(this);
      this.free();
    }
  }
}

/** The members of Node's `fs.promises` `FileHandle` that `envFs` gives. A position of `null` is where the last call ended. */
export interface FileHandle {
  read(buffer: Uint8Array, offset?: number, length?: number, position?: number | null): Promise<{ bytesRead: number; buffer: Uint8Array }>;
  write(buffer: Uint8Array, offset?: number, length?: number, position?: number | null): Promise<{ bytesWritten: number; buffer: Uint8Array }>;
  stat(): Promise<Stats>;
  close(): Promise<void>;
}

export interface IsoGitFsPromises {
  open(path: string, flags?: OpenFlag): Promise<FileHandle>;
  readFile(path: string, options?: string | { encoding?: string }): Promise<Uint8Array | string>;
  writeFile(path: string, data: string | Uint8Array, options?: unknown): Promise<void>;
  unlink(path: string): Promise<void>;
  readdir(path: string): Promise<string[]>;
  mkdir(path: string, options?: unknown): Promise<void>;
  rmdir(path: string): Promise<void>;
  stat(path: string): Promise<Stats>;
  lstat(path: string): Promise<Stats>;
  readlink(path: string): Promise<string>;
  symlink(target: string, path: string): Promise<void>;
  chmod(path: string, mode: number): Promise<void>;
}

/**
 * `env`'s files as isomorphic-git's `fs`; every call runs under `context` (its cancellation and approvals). `bounded`
 * gives each file read its turn, and `handles` each open file its place.
 */
export function envFs(
  env: ExecutionEnv,
  context: Context,
  bounded = <T>(path: string, read: () => Promise<T>): Promise<T> => coreReads.run(context.abortSignal, path, read),
  handles = coreHandles,
): { promises: IsoGitFsPromises } {
  const stat = async (path: string): Promise<Stats> => toStats(value(await env.fileInfo(path, context), path));
  const promises: IsoGitFsPromises = {
    async open(path, flags = "r") {
      if (!FLAGS.includes(flags)) {
        throw Object.assign(new TypeError(`The argument 'flags' must be one of ${FLAGS.join(", ")}. Received ${JSON.stringify(flags)}`), { code: "ERR_INVALID_ARG_VALUE" });
      }
      const free = handles.take(path);
      try {
        const opened = await openFile(env as ExecutionEnv & Partial<Pick<VfsExecutionEnv, "openFile">>, path, flags, context);
        if (!opened.ok && flags === "wx" && opened.error.message.endsWith(": already exists")) throw new FsError("EEXIST", `${path} already exists`, path);
        return new EnvFileHandle(value(opened, path), path, flags, context, free);
      } catch (e) {
        free();
        throw e;
      }
    },
    async readFile(path, options) {
      const encoding = typeof options === "string" ? options : options?.encoding;
      if (encoding === "utf8" || encoding === "utf-8") {
        return value(await bounded(path, () => env.readTextFile(path, context)), path);
      }
      return value(await bounded(path, () => env.readBinaryFile(path, context)), path);
    },
    async writeFile(path, data) {
      value(await env.writeFile(path, data, context), path);
    },
    async unlink(path) {
      const info = value(await env.fileInfo(path, context), path);
      if (info.kind === "directory") throw new FsError("EISDIR", `${path} is a directory`, path);
      value(await env.remove(path, undefined, context), path);
    },
    async readdir(path) {
      return value(await env.listDir(path, context), path).map(entry => entry.name);
    },
    async mkdir(path) {
      if (value(await env.exists(path, context), path)) throw new FsError("EEXIST", `${path} already exists`, path);
      // `createDir` makes missing parents unless told not to; isomorphic-git expects `ENOENT` and creates them itself.
      const made = await env.createDir(path, { recursive: false }, context);
      if (made.ok) return;
      // isomorphic-git creates directories concurrently: one that appeared since the check above is `EEXIST`, which it
      // continues past, whatever error `createDir` reported for it.
      const now = await env.fileInfo(path, context);
      if (now.ok && now.value.kind === "directory") throw new FsError("EEXIST", `${path} already exists`, path);
      throw fail(made.error, path);
    },
    async rmdir(path) {
      const entries = value(await env.listDir(path, context), path);
      if (entries.length > 0) throw new FsError("ENOTEMPTY", `${path} is not empty`, path);
      // `remove` refuses a directory without `recursive`; this one is empty.
      value(await env.remove(path, { recursive: true }, context), path);
    },
    stat,
    lstat: stat,
    async readlink(path) {
      throw new FsError("ENOTSUP", "symbolic links are not supported", path);
    },
    async symlink(target, path) {
      value(await env.writeFile(path, target, context), path);
    },
    async chmod() {},
  };
  return { promises };
}
