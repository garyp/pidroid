// `pidroid:files`: a tool's paths and files, for extensions that run a library of their own over them
// (docs/superpowers/plans/2026-12-28-extension-apis.md). `resolvePath` is how PiDroid's own tools resolve a `path`
// argument, so a computed permission names the path the tool then uses; `envFs` is the `fs` object such a library
// takes, over the call's `ExecutionEnv`. Neither reaches anything by itself: the environment's own calls are what the
// core checks.
import type { Context } from "@earendil-works/chord/context";
import type { ExecutionEnv } from "@earendil-works/pi-durable/env";
import { envFs, OpenFiles, ReadSlots, type FileHandle, type IsoGitFsPromises } from "../iso-fs.ts";
import { toolPath } from "../tool-paths.ts";

/** The promise functions of Node's `fs` that `envFs` provides (see [`bind`]). */
export type NodeFsPromises = IsoGitFsPromises;
export type { FileHandle };

// The turns `envFs` reads take here, apart from the core's: each extension has at most 16 at once and all of them
// together at most 64, so one whose reads never settle leaves the others their turns. With the core's 64 this stays
// well inside the file system's open readers.
const allReads = new ReadSlots(64);
const readsOf = new Map<string, ReadSlots>();
// Open handles have places of their own, in the same numbers. Together with both kinds of reads that is 192 of the 256
// files the file system holds open.
const allHandles = new OpenFiles(64);
const handlesOf = new Map<string, OpenFiles>();

function boundEnvFs(ext: string) {
  let own = readsOf.get(ext);
  if (!own) readsOf.set(ext, (own = new ReadSlots(16)));
  let handles = handlesOf.get(ext);
  if (!handles) handlesOf.set(ext, (handles = new OpenFiles(16, allHandles)));
  return (env: ExecutionEnv, context: Context) =>
    envFs(env, context, (path, read) => own.run(context.abortSignal, path, () => allReads.run(context.abortSignal, path, read)), handles);
}

export function bind(ext: string): {
  /** The extension this instance is bound to. */
  readonly ext: string;
  /**
   * The absolute path `path`, as written, names from the folder `cwd`: what the `write` tool creates or replaces there.
   * `read` and `edit` also try other spellings of a name that names no file (Unicode spaces, decomposed accents, curly
   * apostrophes); this does not. It reads no file, so computed permissions can use it (upstream's
   * `FileSystem.absolutePath` needs an environment, which they do not have).
   */
  resolvePath(path: string, cwd: string): string;
  /**
   * `env`'s files as the `fs` object Node libraries take. Every call runs under `context` (its cancellation), and is
   * authorized as `env`'s own calls are, so give it the call's `api.env` and `context`.
   *
   * Only `promises` (open, readFile, writeFile, unlink, readdir, mkdir, rmdir, stat, lstat, readlink, symlink, chmod), with
   * no callback or sync forms. Where it differs from Node:
   * - `writeFile` and `symlink` create missing parent folders.
   * - The one option read is `readFile`'s encoding, `"utf8"` or `"utf-8"` (anything else gives bytes). The rest are
   *   ignored: `writeFile` replaces the file whatever its `flag` or `encoding` (a string is written as UTF-8), `mkdir`
   *   makes one directory even with `recursive`, `rmdir` removes only an empty one, and `readdir` returns names even
   *   with `withFileTypes`.
   * - No symbolic links (`symlink` writes a file holding the target, `readlink` rejects with `ENOTSUP`) and no modes
   *   (`chmod` does nothing, a file reports mode 0).
   * - `open` takes the flags `r` (the default), `r+`, `w`, `wx` and `a`, and its `FileHandle` has `read`, `write`,
   *   `stat` and `close`, with a buffer and Node's other arguments. An extension has at most 16 open; one more rejects
   *   with `EMFILE`. In `/shared` what a handle writes is saved when it closes.
   * - `readFile` rejects a file that does not fit in memory (read it through a handle), and each extension reads at
   *   most 16 at once. `writeFile` over 32 MiB leaves the old file whole until the new one is complete.
   *
   * An error carries a POSIX `code` (`ENOENT`, `EEXIST`, `ENOTEMPTY`, ...).
   */
  envFs(env: ExecutionEnv, context: Context): { promises: NodeFsPromises };
} {
  return { ext, resolvePath: toolPath, envFs: boundEnvFs(ext) };
}
