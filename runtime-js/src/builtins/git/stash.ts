// What isomorphic-git's `stash` can apply. It applies the differences between each parent of the stash commit and the
// next, skipping ignored paths and submodules, and never reads the stash commit's own files. A file whose content did not
// change is not written, so a change of its mode alone is left out. That restores a stash it made itself, whose trees say
// 100644 for every file. A stash that real git made is mostly laid out otherwise: changes are left out, and the parent
// that holds the untracked files of `git stash -u` reads as removing every tracked file.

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
    !(await leavesOutAChange(fs, dir, parents));
  if (applies) return undefined;
  const untracked = parents[2]?.message.startsWith("untracked files on ") ? `, its untracked files in commit ${parents[2].oid}` : "";
  return (
    `PiDroid's git cannot apply stash@{${refIdx}}, because it would not restore all of it. This is so for most stashes ` +
    `that real git made. Nothing was changed and the stash is kept. Its files are in commit ${oid}${untracked}; readBlob reads them.`
  );
}

/** Whether isomorphic-git's `stash` made the commit, by the message it gives the parents of a stash. */
const isOwn = (message: string) => message.startsWith("stash-Index") || message.startsWith("stash-WorkDir");

/**
 * Whether applying the commits in turn leaves out one of their changes: to an ignored file or a submodule, which
 * isomorphic-git passes over, or to a file's mode (executable, symbolic link), which it does not restore.
 */
async function leavesOutAChange(fs: { promises: NodeFsPromises }, dir: string, commits: { oid: string; message: string }[]): Promise<boolean> {
  let leaves = false;
  for (let i = 1; i < commits.length && !leaves; i++) {
    // The stashes isomorphic-git makes say nothing of modes, and leave ignored files out of their trees, where they then
    // read as removed.
    const own = isOwn(commits[i]!.message);
    await git.walk({
      fs,
      dir,
      trees: [git.TREE({ ref: commits[i - 1]!.oid }), git.TREE({ ref: commits[i]!.oid })],
      map: async (filepath, [from, to]) => {
        if (leaves || (to === null && own)) return null;
        if (filepath === ".") return true;
        if (from !== null && to !== null && (await from.oid()) === (await to.oid()) && (own || (await from.mode()) === (await to.mode()))) {
          return null;
        }
        const type = await (to ?? from)!.type();
        if (type === "tree") return true;
        const mode = own || to === null ? undefined : await to.mode();
        const modeLost = mode !== undefined && mode !== (from === null ? 0o100644 : await from.mode());
        if (type === "commit" || modeLost || (await git.isIgnored({ fs, dir, filepath }))) leaves = true;
        return null;
      },
    });
  }
  return leaves;
}
