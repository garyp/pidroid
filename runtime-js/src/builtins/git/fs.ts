// What the git tool adds to the file system isomorphic-git runs on ([`iso-fs.ts`](../../iso-fs.ts)): a fetch that can
// be undone, and `add` keeping symlinks symlinks.
import type { IsoGitFsPromises } from "../../iso-fs.ts";

/**
 * The files of a git directory a fetch writes before it has the objects they name: the shallow boundary and the remote
 * refs, then the pack, which is unusable until its index is written.
 */
const FETCH_WRITES = /^(shallow|packed-refs|refs\/(remotes|tags)\/.+|objects\/pack\/.+\.pack)$/;

/**
 * `fs` with a fetch into `gitdir` that can be undone. isomorphic-git moves the shallow boundary and the remote refs
 * before it has downloaded and indexed the pack, so a fetch that stops in between leaves them naming commits the
 * repository lacks. Use `promises` for the fetch; if it fails, `undo` puts those files back, through `cleanup` (an fs
 * that still works when the call was cancelled). Once the pack's index is written the fetch is complete and `undo`
 * does nothing.
 */
export function undoableFetch(fs: IsoGitFsPromises, gitdir: string): { promises: IsoGitFsPromises; undo(cleanup: IsoGitFsPromises): Promise<void> } {
  /** What each file held before the fetch first wrote or removed it; `undefined` if it did not exist. */
  const before = new Map<string, Uint8Array | undefined>();
  let complete = false;
  const keep = async (path: string) => {
    if (complete || before.has(path) || !path.startsWith(`${gitdir}/`)) return;
    if (!FETCH_WRITES.test(path.slice(gitdir.length + 1))) return;
    let held: Uint8Array | undefined;
    try {
      held = (await fs.readFile(path)) as Uint8Array;
    } catch (e) {
      if ((e as { code?: string }).code !== "ENOENT") throw e;
    }
    if (!before.has(path)) before.set(path, held);
  };
  return {
    promises: {
      ...fs,
      async writeFile(path, data, options) {
        await keep(path);
        await fs.writeFile(path, data, options);
        if (path.startsWith(`${gitdir}/objects/pack/`) && path.endsWith(".idx")) complete = true;
      },
      async unlink(path) {
        await keep(path);
        await fs.unlink(path);
      },
    },
    async undo(cleanup) {
      if (complete) return;
      const failures: unknown[] = [];
      // What the fetch created goes first, with the folders that leaves empty: a ref can have replaced a folder of
      // refs, or the reverse, and the old one cannot come back while it is there.
      for (const [path, held] of before) {
        if (held !== undefined) continue;
        try {
          await cleanup.unlink(path);
        } catch (e) {
          if ((e as { code?: string }).code !== "ENOENT") failures.push(e);
          continue;
        }
        for (let dir = parent(path); dir.startsWith(`${gitdir}/refs/remotes/`); dir = parent(dir)) {
          if (!(await cleanup.rmdir(dir).then(() => true, () => false))) break;
        }
      }
      for (const [path, held] of before) {
        if (held === undefined) continue;
        try {
          // A folder emptied by the fetch may stand where the file was.
          await cleanup.rmdir(path).catch(() => {});
          await cleanup.mkdir(parent(path)).catch(() => {});
          await cleanup.writeFile(path, held);
        } catch (e) {
          failures.push(e);
        }
      }
      if (failures.length > 0) throw failures[0];
    },
  };
}

function parent(path: string): string {
  return path.slice(0, path.lastIndexOf("/"));
}

// Keeping symlinks symlinks: the file system isomorphic-git runs on has none, so a path the index has as a symlink is
// a plain file holding the link's target.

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
