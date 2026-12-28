// `add` keeping symlinks symlinks: the file system isomorphic-git runs on (`envFs` of `pidroid:files`) has none, so a path
// the index has as a symlink is a plain file holding the link's target.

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
