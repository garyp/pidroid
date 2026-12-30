// What isomorphic-git's `stash` can apply. It applies the differences between each parent of the stash commit and the
// next, skipping ignored paths and submodules, and never reads the stash commit's own files. That restores a stash it made
// itself. A stash that real git made is mostly laid out otherwise: changes are left out, and the parent that holds the
// untracked files of `git stash -u` reads as removing every tracked file.

import git from "isomorphic-git";
import type { NodeFsPromises } from "pidroid:files";

/**
 * Why `apply` and `pop` of the stash at `refIdx` would not restore all of it; `undefined` when they would, or when there
 * is no such stash, which isomorphic-git answers itself.
 */
export async function stashRefusal(fs: { promises: NodeFsPromises }, dir: string, gitdir: string, refIdx: number = 0): Promise<string | undefined> {
  const read = (path: string) =>
    fs.promises.readFile(`${gitdir}/${path}`, "utf8").catch((e: any) => {
      if (e.code === "ENOENT") return undefined;
      throw e;
    });
  // The newest entry is the last line.
  const entry = String((await read("logs/refs/stash")) ?? "").split("\n").filter(Boolean).reverse()[refIdx];
  if (entry === undefined) return undefined;
  const oid = entry.split(" ")[1]!;
  const { commit } = await git.readCommit({ fs, dir, oid });
  const parents = await Promise.all(commit.parent.map(async parent => ({ oid: parent, ...(await git.readCommit({ fs, dir, oid: parent })).commit })));
  // isomorphic-git finds no stash at all when `refs/stash` is only in `packed-refs`.
  const applies =
    (await read("refs/stash")) !== undefined &&
    parents.length > 1 &&
    parents.at(-1)!.tree === commit.tree &&
    !(await skipsAFile(fs, dir, parents.map(p => p.oid)));
  if (applies) return undefined;
  const untracked = parents[2]?.message.startsWith("untracked files on ") ? `, its untracked files in commit ${parents[2].oid}` : "";
  return (
    `PiDroid's git cannot apply stash@{${refIdx}}, because it would not restore all of it. This is so for most stashes ` +
    `that real git made. Nothing was changed and the stash is kept. Its files are in commit ${oid}${untracked}; readBlob reads them.`
  );
}

/** Whether a file that the commits change in turn is one isomorphic-git passes over: an ignored one, or a submodule. */
async function skipsAFile(fs: { promises: NodeFsPromises }, dir: string, commits: string[]): Promise<boolean> {
  let skips = false;
  for (let i = 1; i < commits.length && !skips; i++) {
    await git.walk({
      fs,
      dir,
      trees: [git.TREE({ ref: commits[i - 1]! }), git.TREE({ ref: commits[i]! })],
      map: async (filepath, [from, to]) => {
        // A removed file is not looked at: the stashes isomorphic-git makes leave ignored files out of their trees.
        if (skips || to === null) return null;
        if (filepath === ".") return true;
        if (from !== null && (await from.oid()) === (await to.oid())) return null;
        const type = await to.type();
        if (type === "tree") return true;
        if (type === "commit" || (await git.isIgnored({ fs, dir, filepath }))) skips = true;
        return null;
      },
    });
  }
  return skips;
}
