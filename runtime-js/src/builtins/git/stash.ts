// When isomorphic-git's `stash` may apply a stash. It applies the differences between each parent of the stash commit
// and the next, skipping ignored paths and submodules, and never reads the stash commit's own files. A file whose
// content did not change is not written, so a change of its mode alone is left out. That restores a stash it made
// itself, whose trees say 100644 for every file. A stash that real git made is mostly laid out otherwise: changes are
// left out, and the parent that holds the untracked files of `git stash -u` reads as removing every tracked file. It
// writes over what is in the work tree and the index without looking, so what is in no commit has to be checked first.

import git from "isomorphic-git";
import type { NodeFsPromises } from "pidroid:files";
import { fileId, type Repo } from "./loose.ts";
import { hex } from "./receive.ts";
import { MAX_LISTED } from "./switch.ts";

/**
 * Why `apply` or `pop` (`op`) of the stash at `refIdx` is not to run: it would not restore all of the stash, or it would
 * overwrite changes that are in no commit. `undefined` when it may run, or when there is no such stash, which
 * isomorphic-git answers itself.
 */
export async function stashRefusal(repo: Repo, fs: { promises: NodeFsPromises }, op: string, refIdx: number = 0): Promise<string | undefined> {
  const { dir, gitdir } = repo;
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
  if (applies) {
    const lost = await overwritten(repo, fs, parents);
    if (lost.length === 0) return undefined;
    const more = lost.length > MAX_LISTED ? ` and ${lost.length - MAX_LISTED} more` : "";
    return (
      `\`stash ${op}\` would overwrite uncommitted changes to these files: ${lost.slice(0, MAX_LISTED).join(", ")}${more}. ` +
      `Nothing was changed and the stash is kept. Commit these changes, or set them aside with \`stash push\` and then run ` +
      `\`stash ${op}\` with {refIdx: ${Number(refIdx) + 1}}; move an untracked file elsewhere instead, and \`remove\` a new file from the index before you move it. To discard changes that ` +
      `are not wanted, run checkout with {ref: "HEAD", filepaths, force: true, noUpdateHead: true}. ` +
      `\`stash ${op}\` writes each file as the stash has it, without merging it with a commit, so compare first: ` +
      `readBlob with {oid: "${oid}", filepath} reads the stash's.`
    );
  }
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

/** What applying a stash gives a file on the way: ids of blobs, and `undefined` where it removes the file. */
interface Written {
  work: Set<string | undefined>;
  index: Set<string | undefined>;
}

/** The files that applying the commits in turn writes or removes, as isomorphic-git's `stash` does it. */
async function written(fs: { promises: NodeFsPromises }, dir: string, commits: { oid: string; message: string }[]): Promise<Map<string, Written>> {
  const files = new Map<string, Written>();
  for (let i = 1; i < commits.length; i++) {
    const staged = commits[i]!.message.startsWith("stash-Index");
    await git.walk({
      fs,
      dir,
      trees: [git.TREE({ ref: commits[i - 1]!.oid }), git.TREE({ ref: commits[i]!.oid })],
      map: async (filepath, entries) => {
        if (filepath === ".") return true;
        if (await git.isIgnored({ fs, dir, filepath })) return null;
        const [from, to] = await Promise.all(entries.map(async e => ((await e?.type()) === "blob" ? e!.oid() : undefined)));
        if (from === to) return true;
        let file = files.get(filepath);
        if (file === undefined) files.set(filepath, (file = { work: new Set(), index: new Set() }));
        file.work.add(to);
        // A file that the stash removes keeps the entry it had before the removal.
        if (staged) file.index.add(to ?? from);
        return true;
      },
    });
  }
  return files;
}

/**
 * The id of what is in the work tree at `path`: `undefined` for nothing, and `"folder"` for a folder. `below` is the file
 * that stands where a folder of `path` would be.
 */
async function inWorkTree(repo: Repo, fs: { promises: NodeFsPromises }, path: string): Promise<{ id?: string | undefined; below?: string | undefined }> {
  const names = path.split("/");
  for (let n = 1; n <= names.length; n++) {
    const part = names.slice(0, n).join("/");
    const full = `${repo.dir}/${part}`;
    const info = await fs.promises.lstat(full).catch((e: any) => {
      if (e.code === "ENOENT") return undefined;
      throw e;
    });
    if (info === undefined) return {};
    if (info.isDirectory()) continue;
    const id = info.isSymbolicLink()
      ? (await git.hashBlob({ object: String(await fs.promises.readlink(full)) })).oid
      : hex(await fileId(repo, full, info.size));
    return n === names.length ? { id } : { id, below: part };
  }
  return { id: "folder" };
}

/**
 * The files whose uncommitted changes applying the commits would overwrite or remove. A file is safe when it has what the
 * last commit has, or what the stash gives it.
 */
async function overwritten(repo: Repo, fs: { promises: NodeFsPromises }, commits: { oid: string; message: string }[]): Promise<string[]> {
  const { dir } = repo;
  const files = await written(fs, dir, commits);
  const head = await git.resolveRef({ fs, dir, ref: "HEAD" }).catch(e => {
    if (e instanceof git.Errors.NotFoundError) return undefined;
    throw e;
  });
  const committed = new Map<string, string>();
  const staged = new Map<string, string>();
  const note = (map: Map<string, string>, tree: ReturnType<typeof git.TREE>) =>
    git.walk({
      fs,
      dir,
      trees: [tree],
      map: async (filepath, [e]) => {
        if ((await e!.type()) === "blob") map.set(filepath, await e!.oid());
        return true;
      },
    });
  if (head !== undefined) await note(committed, git.TREE({ ref: head }));
  await note(staged, git.STAGE());

  const lost = new Set<string>();
  for (const [path, { work, index }] of files) {
    if (index.size > 0 && staged.get(path) !== committed.get(path) && !index.has(staged.get(path))) lost.add(path);
    const { id, below } = await inWorkTree(repo, fs, path);
    if (below !== undefined) {
      if (id !== committed.get(below) && [...work].some(v => v !== undefined)) lost.add(below);
    } else if (id !== "folder" && id !== committed.get(path) && !work.has(id)) lost.add(path);
  }
  return [...lost].sort();
}
