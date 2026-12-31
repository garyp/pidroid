// The git tool's own `statusMatrix`, `listFiles` and `resetIndex`, for a repository of any size.
import type { NodeFsPromises } from "pidroid:files";
import { compareBytes, Entries, updateIndex, type Removal } from "./git-index.ts";
import type { Repo } from "./loose.ts";
import type { Progress } from "./receive.ts";
import { MODULE } from "./trees.ts";
import { Ignored, InOrder, pathText, sameId, surelyChanged, walk, workId } from "./walk.ts";

const encoder = new TextEncoder();

/** A list that may be too long for one result: those of its entries that come after a path, as many as fit. */
export class Page<T> {
  readonly entries: T[] = [];
  /** How many the whole list has. */
  total = 0;
  /** The path of the last entry here, when more follow. */
  last: string | undefined;
  private more = false;
  private bytes = 2;
  private readonly after: Uint8Array | undefined;

  /** `after` is a path, or missing for the start of the list; `most` the bytes of entries, as JSON, that a page holds. */
  constructor(
    after: unknown,
    private readonly most: number,
  ) {
    this.after = typeof after === "string" ? encoder.encode(after) : undefined;
  }

  add(path: Uint8Array, make: () => T): void {
    this.total++;
    if (this.more || (this.after !== undefined && compareBytes(path, 0, path.length, this.after) <= 0)) return;
    const made = make();
    this.bytes += encoder.encode(JSON.stringify(made)).length + 1;
    if (this.bytes > this.most && this.entries.length > 0) {
      this.more = true;
      return;
    }
    this.entries.push(made);
    this.last = new TextDecoder().decode(path);
  }

  /** What a call says beside the page; nothing when it has the whole list. */
  get next(): string | undefined {
    return this.more ? `Only ${this.entries.length} of ${this.total} are here. Pass \`after\`: ${JSON.stringify(this.last)} for the next.` : undefined;
  }
}

/** isomorphic-git's row for a file: its path, and what the commit, the work tree and the index have of it. */
export type Row = [string, number, number, number];

export interface StatusOptions {
  filepaths?: string[] | undefined;
  /** Whether ignored files are listed too. */
  ignored: boolean;
  /** Whether the index gets the times of files that were read and found to be as staged. */
  refresh: boolean;
  after?: unknown;
  /** The bytes of rows that a page holds. */
  pageBytes: number;
}

/**
 * The rows of isomorphic-git's `statusMatrix` that are not `[path, 1, 1, 1]`, in the order of the index, and how many
 * files were looked at. A file is read only when its size and time do not tell. Only for a turn on the repository.
 */
export async function statusRows(repo: Repo, fs: NodeFsPromises, tree: string | undefined, options: StatusOptions, report: Progress): Promise<{ page: Page<Row>; checked: number }> {
  const { env, context, gitdir, pace } = repo;
  const rules = new Ignored(repo, fs);
  const page = new Page<Row>(options.after, options.pageBytes);
  const fresh = new Entries();
  const order = new InOrder();
  let checked = 0;
  const { filepaths, ignored, refresh } = options;
  try {
    await walk(repo, { roots: [tree], index: true, work: true, filepaths }, at => {
      const { index, work, trees: [head] } = at;
      if (at.folder) {
        if (ignored || head !== undefined || at.tracked) return undefined;
        return rules.folder(pathText(at)).then(all => !all);
      }
      if (!at.chosen || head?.mode === MODULE || index?.mode === MODULE) return undefined;
      report("Looking for changes", ++checked);
      const row = (work: number, staged: number) => (): void => {
        if (head === undefined || work !== 1 || staged !== 1) page.add(at.path, () => [pathText(at), head === undefined ? 0 : 1, work, staged]);
      };
      if (index === undefined && head === undefined) {
        if (ignored) return order.after(row(2, 0));
        return rules.file(pathText(at)).then(out => {
          if (out) checked--;
          else return order.after(row(2, 0));
        });
      }
      const staged = index === undefined ? 0 : head !== undefined && sameId(index.oid, head.oid) ? 1 : 3;
      if (work === undefined) {
        // One that is not in the work tree on purpose is as it was staged.
        const same = staged === 3 ? 2 : staged;
        return order.after(index?.skip ? row(same, same) : row(0, staged));
      }
      if (index?.clean && staged === 1) return undefined;
      if (staged === 1 && surelyChanged(at)) return order.after(row(2, 1));
      return order.add(work.size, async () => {
        const id = await workId(repo, at);
        const mine = head !== undefined && sameId(id, head.oid) ? 1 : 2;
        if (index === undefined || !sameId(id, index.oid)) return row(mine, staged);
        return () => {
          if (refresh && !index.clean && index.stage === 0 && !index.intentToAdd && fresh.hasRoom) {
            fresh.add(at.path, { mode: index.mode, size: work.size, mtimeMs: work.mtimeMs, skip: index.skip }, index.oid);
          }
          row(mine, mine)();
        };
      });
    });
    await order.finish();
  } catch (e) {
    await order.settle();
    throw e;
  }
  if (fresh.count > 0) await updateIndex(env, context, gitdir, pace, fresh, { files: [], folders: [] });
  return { page, checked };
}

/** The paths of the files in the index, or in `tree` when it is given. */
export async function listPaths(repo: Repo, tree: string | undefined, after: unknown, pageBytes: number): Promise<Page<string>> {
  const page = new Page<string>(after, pageBytes);
  await walk(repo, { roots: tree === undefined ? [] : [tree], index: tree === undefined, work: false }, at => {
    if (!at.folder) page.add(at.path, () => pathText(at));
  });
  return page;
}

/** Makes the index have of `filepaths`, files or folders, what `tree` has. The work tree stays. Only for a turn on the repository. */
export async function resetPaths(repo: Repo, tree: string | undefined, filepaths: string[]): Promise<void> {
  const { env, context, gitdir, pace } = repo;
  const set = new Entries();
  const gone: Removal = { files: [], folders: [] };
  await walk(repo, { roots: [tree], index: true, work: true, filepaths }, async at => {
    if (at.folder || !at.chosen) return;
    const { index, work, trees: [to] } = at;
    if (to === undefined) {
      if (index !== undefined) gone.files.push(pathText(at));
      return;
    }
    if (index !== undefined && index.stage === 0 && !index.intentToAdd && index.mode === to.mode && sameId(index.oid, to.oid)) return;
    const same = work !== undefined && to.mode !== MODULE && sameId(await workId(repo, at), to.oid);
    // Without a size and time the file is read to find out whether it is as staged.
    set.add(at.path, { mode: to.mode, size: same ? work.size : 0, mtimeMs: same ? work.mtimeMs : 0, skip: work === undefined && index?.skip === true }, to.oid);
  });
  if (set.count > 0 || gone.files.length > 0) await updateIndex(env, context, gitdir, pace, set, gone);
}
