// The `fs` object isomorphic-git runs on (https://isomorphic-git.org/docs/en/fs), backed by a Pi Durable
// `ExecutionEnv`. Only the promise API is provided; isomorphic-git detects `promises` and uses it.
//
// `ExecutionEnv` has no symlinks, modes or inode numbers. A file reports mode 0, which isomorphic-git reads as "this
// file system cannot tell the mode" (`_modeUnknown` and `GitIndex.insert` in isomorphic-git 1.45.16): it then compares
// files by content alone and a file staged as executable (100755) keeps that mode when it is added again, as git does
// with `core.filemode` false. A directory reports 40000. `lstat` is `stat`, and `chmod` does nothing. Symbolic links
// are handled as git does with `core.symlinks` false: `symlink` writes a plain file whose text is the link's target, and
// `readlink` rejects with `ENOTSUP` (isomorphic-git's `FileSystem` wrapper treats that as "not a symlink"). A path
// staged as a symlink (120000) loses that mode when isomorphic-git adds it again, so the git built-in restores it after
// `add` (`index.ts`).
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

/** `env`'s files as isomorphic-git's `fs`; every call runs under `context` (its cancellation and approvals). */
export function envFs(env: ExecutionEnv, context: Context): { promises: IsoGitFsPromises } {
  const stat = async (path: string): Promise<Stats> => toStats(value(await env.fileInfo(path, context), path));
  const promises: IsoGitFsPromises = {
    async readFile(path, options) {
      const encoding = typeof options === "string" ? options : options?.encoding;
      if (encoding === "utf8" || encoding === "utf-8") return value(await env.readTextFile(path, context), path);
      return value(await env.readBinaryFile(path, context), path);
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

/** The isomorphic-git functions `addKeepingSymlinks` uses. */
interface IsoGit {
  add(options: any): Promise<unknown>;
  walk(options: any): Promise<any>;
  updateIndex(options: any): Promise<unknown>;
  STAGE(): unknown;
}

/** The index's blob entries, as path to [mode, oid]. */
async function stagedBlobs(git: IsoGit, options: Record<string, any>): Promise<Map<string, [number, string]>> {
  const { fs, dir, gitdir, cache } = options;
  const entries: [string, number, string][] = await git.walk({
    fs,
    dir,
    gitdir,
    cache,
    trees: [git.STAGE()],
    map: async (filepath: string, [entry]: any[]) => {
      if (!entry || (await entry.type()) !== "blob") return undefined;
      return [filepath, await entry.mode(), await entry.oid()];
    },
  });
  return new Map(entries.map(([p, mode, oid]) => [p, [mode, oid]]));
}

/**
 * isomorphic-git's `add` with `options`, keeping the symlink mode (120000) of every path the index had as a symlink.
 * The file system here has no symlinks, so such a path is a plain file holding the link's target and isomorphic-git
 * would stage it as a regular file (`GitIndex.insert` keeps a staged mode only for regular files). git with
 * `core.symlinks` false keeps the recorded type instead, and so does this: the new content is staged with mode 120000.
 */
export async function addKeepingSymlinks(git: IsoGit, options: Record<string, any>): Promise<unknown> {
  const before = await stagedBlobs(git, options);
  const links = [...before].filter(([, [mode]]) => mode === 0o120000).map(([p]) => p);
  const result = await git.add(options);
  if (links.length === 0) return result;
  const after = await stagedBlobs(git, options);
  const { fs, dir, gitdir, cache } = options;
  for (const filepath of links) {
    const now = after.get(filepath);
    if (now === undefined || now[0] === 0o120000) continue;
    await git.updateIndex({ fs, dir, gitdir, cache, filepath, oid: now[1], mode: 0o120000 });
  }
  return result;
}
