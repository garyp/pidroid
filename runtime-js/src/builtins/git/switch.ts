// Makes the work tree and the index those of another commit, in a repository of any size: what `checkout`, `pull`, `merge`
// and the like do with files. The trees, the index and the work tree are gone through together three times. The first
// time finds what is in the way and changes nothing; the second removes files, the third writes files and the index.
// Until the index is in its place, a second run of the same command finishes what a stopped one began.
// A write that is stopped answers at once, whether it is then carried out, left out or left part done, so the writes of
// `apply` take no stop signal: each is waited for, and the stop ends the run before the next one.
import { withoutAbortSignal } from "@earendil-works/chord/context";
import git from "isomorphic-git";
import { envFs } from "pidroid:files";
import { PackError } from "./entries.ts";
import { isShared, must, Output, removeStale, temporaryFile } from "./files.ts";
import { NewIndex } from "./git-index.ts";
import type { Repo } from "./loose.ts";
import { hex, type Progress } from "./receive.ts";
import { MODULE } from "./trees.ts";
import { InOrder, pathText, sameId, surelyChanged, walk, workId, type At, type Staged, type TreeEntry, type Work } from "./walk.ts";
import type { Skipped } from "./checkout.ts";

/** A file up to this size is written in one call. */
const SMALL = 1 << 20;
/** What a file that is to be written counts for among those written at once, as its size is not known: as many as may run. */
const WRITE_BYTES = 256 << 10;
/** The most paths a message or a result names. */
export const MAX_LISTED = 100;

/** The files in a conflict of a merge, by path: those of the base, ours and theirs. */
export type Conflicts = Map<string, (TreeEntry | undefined)[]>;

export interface SwitchOptions {
  /** Replaces what is in the way. */
  force?: boolean;
  /** Only these files and folders. */
  filepaths?: string[] | undefined;
  /**
   * `switch` goes to `to`. `restore` puts back files as the index has them. `overlay` puts back files as `to` has them,
   * and leaves those it lacks, but where one is in the way of a file or folder of `to`. `abort` ends a merge: what the
   * merge did to files goes, and changes that were there before it stay.
   */
  kind?: "switch" | "restore" | "overlay" | "abort";
  /**
   * The tree of the last commit. With it, what `to` has the same is left as it is, whatever was done to it, and a change
   * that was staged is in the way like any other. Without it such a change is lost where `to` has another file.
   */
  head?: string | undefined;
  /** Files to stage as in conflict. */
  conflicts?: Conflicts | undefined;
  /** What a refusal says after the files in the way; without it, what to do about a file cut short. */
  advice?: string | undefined;
}

/** What there is to do. */
export interface Plan {
  /** The first `MAX_LISTED` of the files that are in the way, and how many there are. */
  blocking: string[];
  blockingCount: number;
  /** How many entries the new index has, and whether one needs the longer form. */
  entries: number;
  extended: boolean;
  /** How many files are to be removed and to be written, and whether the index changes. */
  removals: number;
  writes: number;
  index: boolean;
  /** Whether a folder has to go. It can be all there is to remove, after a run that was stopped. */
  folders: boolean;
}

/**
 * What to do with a file. `leave`: nothing, and the index has none. `keep`: nothing. `forget`: the index lets go of it.
 * `remove`: the same, and the file goes. `stage`: the work tree has it, or is not to. `module`: only its folder is there.
 */
type Action = "leave" | "keep" | "forget" | "remove" | "stage" | "module" | "write" | "blocked";

/** A folder on the way, as a pass sees it. */
interface Frame {
  /** The path of the folder that makes way for a file, when this is it or in it. */
  replaced?: string | undefined;
  /** The path of a folder to be made where there is a file that is not to go. */
  blocked?: string | undefined;
  /** Storage cannot have what is in it. */
  skip: boolean;
  /** Nothing is in the work tree there. */
  fresh: boolean;
  /** Names in it of folders that make way for a file. */
  files?: Set<string>;
  /** In /shared, where names that differ by case only are one: those `to` has, those that stay, those to be written. */
  names?: { to: Set<string>; stay: Set<string>; wanted: Map<string, string> };
}

const same = (a: TreeEntry | undefined, b: TreeEntry | undefined): boolean =>
  a === undefined || b === undefined ? a === b : a.mode === b.mode && sameId(a.oid, b.oid);

/** One time through. */
class Pass {
  private readonly stack: Frame[];
  private readonly shared: boolean;

  constructor(
    private readonly repo: Repo,
    private readonly options: SwitchOptions,
  ) {
    this.shared = isShared(repo.dir);
    this.stack = [this.frame({ skip: false, fresh: false })];
  }

  private frame(f: Frame): Frame {
    return this.shared ? { ...f, names: { to: new Set(), stay: new Set(), wanted: new Map() } } : f;
  }

  get here(): Frame {
    return this.stack[this.stack.length - 1];
  }

  private name(at: At): string {
    const path = pathText(at);
    return path.slice(path.lastIndexOf("/") + 1);
  }

  /** Whether `to` has another name in the folder that is the same in /shared. Notes this one. */
  private isDouble(at: At): boolean {
    const { names } = this.here;
    if (names === undefined || !at.storable) return false;
    const name = this.name(at).toLowerCase();
    if (names.to.has(name)) return true;
    names.to.add(name);
    return false;
  }

  /** Goes into a folder; `false` for one where there is nothing to do. */
  enter(at: At): boolean {
    const { here } = this;
    const to = at.trees[0];
    const replaced = here.replaced ?? (here.files?.has(this.name(at)) ? pathText(at) : undefined);
    if (at.chosen && !at.tracked && at.trees.every(t => t === undefined) && replaced === undefined) return false;
    const inTheWay = to !== undefined && at.other !== undefined && !at.other.folder && (!at.other.tracked || !at.chosen);
    this.stack.push(this.frame({
      replaced,
      blocked: here.blocked ?? (inTheWay ? pathText(at) : undefined),
      skip: here.skip || !at.storable || (to !== undefined && this.isDouble(at)),
      fresh: at.work === undefined,
    }));
    return true;
  }

  leave(): Frame {
    return this.stack.pop() as Frame;
  }

  /** What `to` has of the file. */
  target(at: At): TreeEntry | undefined {
    return this.options.kind === "restore" ? at.index : at.trees[0];
  }

  /** What to do with the file `at`, and whose way it is in when it is `blocked`, if not its own. A function reads the file to find out. */
  decide(at: At): { action: Action | (() => Promise<Action>); path?: string | undefined; skip: boolean } {
    const { here, options: { force = false, kind = "switch", filepaths } } = this;
    const { index, work, other } = at;
    const to = this.target(at);
    const settled = (action: Action, path?: string) => ({ action, path, skip: false });
    if (to === undefined) {
      if (index === undefined) {
        if (here.replaced !== undefined) return force ? settled("remove") : settled("blocked", here.replaced);
        if (work === undefined) return settled("leave");
        // A file that is named to be replaced by force goes even when git does not know it.
        if (force && filepaths?.includes(pathText(at)) && kind === "overlay") return settled("remove");
        return this.stays(at, "leave");
      }
      if (kind === "restore") return settled("keep");
      // What `to` has a folder or a file in the place of has to go.
      if (kind === "overlay" && here.replaced === undefined && !at.folderInRoot) return work === undefined ? settled("keep") : this.stays(at, "keep");
      // Added since the last commit, and `to` does not know it either.
      if (asInLastCommit(this.options, at) && here.replaced === undefined) return settled("keep");
      if (this.staged(at)) return settled("blocked");
      if (index.mode === MODULE || work === undefined) return settled("forget");
      if (force || index.clean || (kind === "abort" && index.stage !== 0)) return settled("remove");
      if (index.stage !== 0 || surelyChanged(at)) return settled("blocked");
      return { action: async () => (sameId(await workId(this.repo, at), index.oid) ? "remove" : "blocked"), skip: false };
    }

    // The index is not to keep files below this one, also where the work tree has no folder for them.
    if (this.options.kind === "overlay") (here.files ??= new Set()).add(this.name(at));
    const double = this.isDouble(at);
    // A conflict is staged also where the work tree already has the file.
    const conflict = this.options.conflicts?.has(pathText(at)) === true;
    if (!conflict && asInLastCommit(this.options, at)) return settled(index === undefined ? "leave" : "keep");
    if (this.staged(at)) return settled("blocked");
    if (kind === "restore" && (index as Staged).stage !== 0) return settled("blocked");
    const equal = !conflict && index?.stage === 0 && !index.intentToAdd && same(index, to);
    if (equal && !force) return settled("keep");
    if (!at.storable || here.skip || double || (index?.skip && work === undefined)) return { action: equal ? "keep" : "stage", skip: true };
    if (to.mode === MODULE) {
      if (equal) return settled("keep");
      if (work === undefined) return settled(here.blocked === undefined ? "module" : "blocked", here.blocked);
      if (index === undefined) return settled("blocked");
      if (force || index.clean) return settled("module");
      if (index.stage !== 0 || surelyChanged(at)) return settled("blocked");
      return { action: async () => (sameId(await workId(this.repo, at), index.oid) ? "module" : "blocked"), skip: false };
    }
    if (here.blocked !== undefined) return settled("blocked", here.blocked);
    if (work === undefined) {
      if (other?.folder) (here.files ??= new Set()).add(this.name(at));
      else if (other !== undefined && here.names !== undefined) {
        const name = this.name(at).toLowerCase();
        if (here.names.stay.has(name)) return settled("blocked");
        here.names.wanted.set(name, pathText(at));
      }
      return settled("write");
    }
    const known = index !== undefined && index.mode !== MODULE ? index : undefined;
    if (known?.clean) return settled(sameId(known.oid, to.oid) ? (equal ? "keep" : "stage") : "write");
    const replaces = force || (kind === "abort" && known !== undefined && known.stage !== 0);
    return {
      action: async () => {
        const id = await workId(this.repo, at);
        if (sameId(id, to.oid)) return "stage";
        return replaces || (known?.stage === 0 && sameId(id, known.oid)) ? "write" : "blocked";
      },
      skip: false,
    };
  }

  /** `action` for a file that stays in the work tree: blocked when `to` has a file whose name is the same in /shared. */
  private stays(at: At, action: "leave" | "keep"): { action: Action; path?: string | undefined; skip: boolean } {
    const { names } = this.here;
    if (names !== undefined) {
      const name = this.name(at).toLowerCase();
      names.stay.add(name);
      const wanted = names.wanted.get(name);
      if (wanted !== undefined) return { action: "blocked", path: wanted, skip: false };
    }
    return { action, skip: false };
  }

  /** Whether the index has a change to the last commit that is not in `to`. */
  private staged({ index, trees: [to, head] }: At): boolean {
    if (this.options.head === undefined || this.options.force) return false;
    if (index !== undefined && index.stage !== 0) return true;
    return !same(index, head) && !same(index, to);
  }
}

/** Whether the last commit has the same file as `to`, is asked about, and the file is not in conflict. */
const asInLastCommit = ({ head, force }: SwitchOptions, { index, trees: [to, last] }: At): boolean =>
  head !== undefined && !force && (index?.stage ?? 0) === 0 && same(to, last);

const roots = (to: string | undefined, { head }: SwitchOptions): (string | undefined)[] => (head === undefined ? [to] : [to, head]);

/** Goes through all of it, and gives `each` the decisions in order; `clear` is whether only what goes is of interest. */
async function pass(
  repo: Repo,
  to: string | undefined,
  options: SwitchOptions,
  each: {
    file(at: At, action: Action, skip: boolean, frame: Frame, way: string | undefined): Promise<(() => Promise<void> | void) | undefined> | (() => Promise<void> | void) | undefined;
    passed?(entry: Uint8Array): Promise<void> | void;
    leave?(at: At, frame: Frame): Promise<void> | void;
    clear?: boolean;
  },
): Promise<void> {
  const state = new Pass(repo, options);
  const order = new InOrder();
  const passed = each.passed && ((entry: Uint8Array) => order.after(() => each.passed?.(entry)));
  try {
    await walk(repo, { roots: roots(to, options), index: true, work: true, filepaths: options.filepaths, passed }, at => {
      if (at.folder) return state.enter(at);
      const frame = state.here;
      const { action, path, skip } = state.decide(at);
      if (each.clear) {
        const target = state.target(at);
        // What is written over another file needs no room made for it.
        if (target !== undefined && target.mode !== MODULE) return undefined;
      }
      if (typeof action === "function") return order.add(at.work?.size ?? 0, async () => each.file(at, await action(), skip, frame, path));
      if (action === "write" || action === "remove" || action === "module") return order.add(WRITE_BYTES, async () => each.file(at, action, skip, frame, path));
      const tell = each.file(at, action, skip, frame, path) as (() => Promise<void> | void) | undefined;
      return tell && order.after(tell);
    }, async at => {
      const frame = state.leave();
      if (each.leave === undefined) return;
      if (frame.replaced === undefined && (at.trees[0] !== undefined || !at.tracked)) return;
      await order.finish();
      await each.leave(at, frame);
    });
    await order.finish();
  } catch (e) {
    await order.settle();
    throw e;
  }
}

/** Finds what there is to do to go to the tree `to`, and what is in the way. Changes nothing. */
export async function plan(repo: Repo, to: string | undefined, options: SwitchOptions, report: Progress): Promise<Plan> {
  const p: Plan = { blocking: [], blockingCount: 0, entries: 0, extended: false, removals: 0, writes: 0, index: false, folders: false };
  let seen = 0;
  let last: string | undefined;
  await pass(repo, to, options, {
    passed(entry) {
      p.entries++;
      if (entry[60] & 0x40) p.extended = true;
    },
    file(at, action, skip, _, way) {
      report("Analyzing workdir", ++seen);
      return () => {
        const { index, stages } = at;
        if (action === "leave") return;
        if (action === "blocked") {
          const path = way ?? pathText(at);
          // A folder is in the way once, whatever is in it.
          if (path === last) return;
          last = path;
          p.blockingCount++;
          if (p.blocking.length < MAX_LISTED) p.blocking.push(path);
          return;
        }
        if (action === "keep") {
          p.entries += stages?.length ?? 1;
          if (index?.skip || index?.intentToAdd) p.extended = true;
          return;
        }
        p.index = true;
        if (action === "remove" || (action === "module" && at.work !== undefined)) p.removals++;
        if (action === "forget" || action === "remove") return;
        p.entries += options.conflicts?.get(pathText(at))?.filter(Boolean).length ?? 1;
        if (skip) p.extended = true;
        if (action === "write") p.writes++;
      };
    },
    leave(at) {
      if (at.work !== undefined) p.folders = true;
    },
  });
  return p;
}

const CUT_SHORT = "If PiDroid was closed while it wrote such a file, the file is empty or cut short: look at it, and if so delete it and run the same command again.";

/** The error for files that are in the way. */
export function blockedError({ blocking, blockingCount }: Pick<Plan, "blocking" | "blockingCount">, advice = CUT_SHORT): Error {
  const e = new git.Errors.CheckoutConflictError(blocking);
  if (blockingCount > blocking.length) e.message += ` and ${blockingCount - blocking.length} more`;
  // A small file is written in place, under its own name.
  e.message += `. ${advice}`;
  return e;
}

const changedMeanwhile = (path: string): Error =>
  new Error(`${path} changed while the files were being written, so this stopped before it. Look at the file, then run the same command again.`);

/** Refuses when the file `at` is not what the walk found. */
async function recheck({ env, context, dir }: Repo, path: string, work: Work | undefined): Promise<void> {
  const info = await env.fileInfo(`${dir}/${path}`, context);
  if (!info.ok) {
    if (info.error.code !== "not_found" && info.error.code !== "not_directory") must(info);
    if (work !== undefined) throw changedMeanwhile(path);
    return;
  }
  if (work === undefined || info.value.kind === "directory" || info.value.size !== work.size || info.value.mtimeMs !== work.mtimeMs) throw changedMeanwhile(path);
}

/** Writes the blob `oid` as the file `path`, whose size and time it gives; `undefined` when storage does not take the name. */
async function writeFile(repo: Repo, path: string, oid: string, fresh: boolean, work: Work | undefined): Promise<{ size: number; mtimeMs: number } | undefined> {
  const { env, context, dir, gitdir, store } = repo;
  const full = `${dir}/${path}`;
  let small: Uint8Array | undefined;
  let large: Output | undefined;
  let size = 0;
  try {
    await store.stream(oid, (type, all) => {
      if (type !== "blob") throw new PackError("a file is not one");
      if (all <= SMALL) {
        const whole = (small = new Uint8Array(all));
        return b => {
          whole.set(b, size);
          size += b.length;
          return undefined;
        };
      }
      // It gets its name when it is whole: half of one would count as the user's change.
      const file = (large = new Output(env, isShared(dir) ? full : temporaryFile(gitdir), context, repo.pace.signal));
      return b => {
        size += b.length;
        return file.add(b);
      };
    });
    if (!fresh) await recheck(repo, path, work);
    repo.pace.signal.throwIfAborted();
    if (large !== undefined) {
      if (!isShared(dir)) must(await env.createDir(full.slice(0, full.lastIndexOf("/")), { recursive: true }, context));
      await large.place(full);
    } else must(await env.writeFile(full, small as Uint8Array, context));
  } catch (e) {
    await large?.discard();
    if ((e as { code?: string }).code === "invalid" || (e as { code?: string }).code === "EINVAL") return undefined;
    throw e;
  }
  const { mtimeMs } = must(await env.fileInfo(full, context));
  return { size, mtimeMs };
}

/**
 * Goes to the tree `to` as `planned`, and gives the files whose names storage does not take: the index says of them that
 * they are not in the work tree. A file that is not what the walk before it found stops it. Only for a turn on the
 * repository.
 */
export async function apply(repo: Repo, to: string | undefined, planned: Plan, options: SwitchOptions, report: Progress): Promise<Skipped> {
  const { env, dir, gitdir, pace: { signal } } = repo;
  const context = withoutAbortSignal(repo.context);
  /** `repo` for writing. */
  const held: Repo = { ...repo, context };
  const result: Skipped = { skipped: [], count: 0 };
  if (planned.blockingCount > 0) throw blockedError(planned, options.advice);
  if (!planned.index) return result;
  const total = planned.removals + planned.writes;
  let done = 0;
  const count = (): void => report("Updating workdir", ++done, total);
  await removeStale(env, context, gitdir);

  if (planned.removals > 0 || planned.folders) {
    const { rmdir } = envFs(env, context).promises;
    await pass(repo, to, options, {
      clear: true,
      file(at, action, _skip, _frame, way) {
        if (action === "blocked") throw blockedError({ blocking: [way ?? pathText(at)], blockingCount: 1 }, options.advice);
        if (at.work === undefined || (action !== "remove" && action !== "module")) return undefined;
        return (async () => {
          const path = pathText(at);
          await recheck(held, path, at.work);
          signal.throwIfAborted();
          must(await env.remove(`${dir}/${path}`, { force: true }, context));
          return count;
        })();
      },
      async leave(at, frame) {
        if (at.work === undefined) return;
        const path = pathText(at);
        signal.throwIfAborted();
        try {
          await rmdir(`${dir}/${path}`);
        } catch (e) {
          // One that is not empty stays, but where a file is to be.
          const { code } = e as { code?: string };
          if (code !== "ENOTEMPTY" && code !== "ENOENT") throw e;
          if (code === "ENOTEMPTY" && frame.replaced !== undefined) throw blockedError({ blocking: [frame.replaced], blockingCount: 1 }, options.advice);
        }
      },
    });
  }

  // Of a file that is written it may turn out that storage does not take its name, which needs the longer form.
  const index = new NewIndex(env, context, gitdir, planned.entries, planned.extended || planned.writes > 0, signal);
  let entries = 0;
  try {
    await pass(repo, to, options, {
      passed(entry) {
        entries++;
        return index.copy(entry);
      },
      file(at, action, skip, frame, way) {
        if (action === "leave" || action === "forget" || action === "remove") return undefined;
        const path = pathText(at);
        if (action === "blocked") throw blockedError({ blocking: [way ?? path], blockingCount: 1 }, options.advice);
        if (action === "keep") {
          return async () => {
            for (const { bytes } of at.stages ?? [at.index as Staged]) {
              entries++;
              await index.copy(bytes);
            }
          };
        }
        const { mode, oid } = (options.kind === "restore" ? at.index : at.trees[0]) as TreeEntry;
        const put = async (is: { size: number; mtimeMs: number } | undefined, left: boolean): Promise<void> => {
          if (left) {
            result.count++;
            if (result.skipped.length < MAX_LISTED) result.skipped.push(path);
          }
          const { size, mtimeMs } = is ?? { size: 0, mtimeMs: 0 };
          const conflict = options.conflicts?.get(path);
          if (conflict === undefined) {
            entries++;
            await index.entry(at.path, { mode, size, mtimeMs, skip: left }, oid);
          }
          for (const [i, side] of conflict?.entries() ?? []) {
            if (side === undefined) continue;
            entries++;
            await index.entry(at.path, { mode: side.mode, size: 0, mtimeMs: 0, stage: i + 1 }, side.oid);
          }
        };
        if (action === "stage") return () => put(at.work, skip);
        if (action === "module") {
          return (async () => {
            signal.throwIfAborted();
            must(await env.createDir(`${dir}/${path}`, { recursive: true }, context));
            return () => put(undefined, false);
          })();
        }
        return (async () => {
          const is = await writeFile(held, path, hex(oid), frame.fresh, at.work);
          return () => {
            count();
            return put(is, is === undefined);
          };
        })();
      },
    });
    if (entries !== planned.entries) throw new Error("Files changed while they were being written. Run the same command again.");
    // A stop that came after the last file.
    signal.throwIfAborted();
    await index.finish();
  } catch (e) {
    await index.abandon();
    throw e;
  }
  return result;
}
