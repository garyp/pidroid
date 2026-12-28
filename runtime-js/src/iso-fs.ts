// The `fs` object isomorphic-git runs on (https://isomorphic-git.org/docs/en/fs), backed by a Pi Durable
// `ExecutionEnv`. Only the promise API is provided; isomorphic-git detects `promises` and uses it.
//
// `ExecutionEnv` has no symlinks, modes or inode numbers. A file reports mode 0, which isomorphic-git reads as "this
// file system cannot tell the mode" (`_modeUnknown` and `GitIndex.insert` in isomorphic-git 1.45.16): it then compares
// files by content alone and a file staged as executable (100755) keeps that mode when it is added again, as git does
// with `core.filemode` false. A directory reports 40000. `lstat` is `stat`, and `chmod` does nothing. Symbolic links
// are handled as git does with `core.symlinks` false: `symlink` writes a plain file whose text is the link's target, and
// `readlink` rejects with `ENOTSUP` (isomorphic-git's `FileSystem` wrapper treats that as "not a symlink"). A path
// staged as a symlink (120000) loses that mode when isomorphic-git adds it again, so whoever adds restores it after
// `add`.
//
// Errors carry the POSIX `code` isomorphic-git branches on (`ENOENT` to create missing parents or treat a path as
// absent, `EEXIST` and `ENOTEMPTY` to continue). `ExecutionEnv`'s `FileErrorCode` has no equivalent of the last two,
// so `mkdir` and `rmdir` check for them first.
import type { Context } from "@earendil-works/chord/context";
import type { ExecutionEnv, FileError, FileInfo, Result } from "@earendil-works/pi-durable/env";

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

/** The core's own reads. `pidroid:files` brings its own turns, so no extension can hold these. */
const coreReads = new ReadSlots(64);

export interface IsoGitFsPromises {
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
 * gives each file read its turn.
 */
export function envFs(
  env: ExecutionEnv,
  context: Context,
  bounded = <T>(path: string, read: () => Promise<T>): Promise<T> => coreReads.run(context.abortSignal, path, read),
): { promises: IsoGitFsPromises } {
  const stat = async (path: string): Promise<Stats> => toStats(value(await env.fileInfo(path, context), path));
  const promises: IsoGitFsPromises = {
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
