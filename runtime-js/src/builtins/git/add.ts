// `git add`: the work tree and the index are gone through together, both in the order of their paths' bytes, so neither
// is held whole. A file whose size and time are those in the index is not read.
import type { FileInfo } from "@earendil-works/pi-durable/env";
import git from "isomorphic-git";
import type { NodeFsPromises } from "pidroid:files";
import { must } from "./files.ts";
import { eachEntry, Entries, IndexReader, smallIndex, split, updateIndex, type Removal } from "./git-index.ts";
import { fileId, storeFile, type Repo } from "./loose.ts";
import { MAX_READ } from "./objects.ts";
import type { Pace } from "./pace.ts";
import { hex, type Progress } from "./receive.ts";
import { MODULE } from "./trees.ts";

const encoder = new TextEncoder();
const LINK = 0o120000;
const PLAIN = 0o100644;

/**
 * `path`, as a command names it, from the top of the work tree `dir`: `""` is the top itself. `undefined` when it is
 * in a git folder.
 */
export function pathInTree(dir: string, path: unknown): string | undefined {
  if (typeof path !== "string") throw new git.Errors.MissingParameterError("filepath");
  const parts: string[] = [];
  for (const part of (path === dir || path.startsWith(`${dir}/`) ? path.slice(dir.length) : path).split("/")) {
    if (part === "" || part === ".") continue;
    if (part !== "..") parts.push(part);
    else if (parts.pop() === undefined) throw new Error(`${path} is outside the repository.`);
  }
  return parts.includes(".git") ? undefined : parts.join("/");
}

/**
 * The file system for the ignore rules, which are read again for each file they are asked about. `plain` is whether no
 * rule read so far makes an exception or has a set of characters.
 */
function rulesFs(fs: NodeFsPromises): { plain: boolean; promises: NodeFsPromises } {
  const known = new Map<string, Promise<Uint8Array | string>>();
  const rules = {
    plain: true,
    promises: {
      ...fs,
      readFile(path: string, options?: string | { encoding?: string }) {
        if (path === undefined) return fs.readFile(path, options);
        let read = known.get(path);
        if (read === undefined) {
          read = fs.readFile(path, options).then(text => {
            if (typeof text === "string" && /^(?!#).*[![]/m.test(text)) rules.plain = false;
            return text;
          });
          known.set(path, read);
        }
        return read;
      },
    },
  };
  return rules;
}

/** A name that no rule means. */
const ANY_NAME = "\u0001".repeat(12);

interface Item {
  name: string;
  /** What it is sorted by: a folder's name counts as ending in a slash. */
  key: string;
  info: FileInfo;
}

/** Orders text as its UTF-8 bytes are ordered. */
function compareText(a: string, b: string): number {
  const n = Math.min(a.length, b.length);
  for (let i = 0; i < n; i++) {
    let x = a.charCodeAt(i);
    let y = b.charCodeAt(i);
    if (x === y) continue;
    // A surrogate is part of a character past all others.
    if (x >= 0xd800 && x < 0xe000) x += 0x10000;
    if (y >= 0xd800 && y < 0xe000) y += 0x10000;
    return x - y;
  }
  return a.length - b.length;
}

const RUN = 1024;

/** Sorts `items` by their keys. */
async function sorted(items: Item[], pace: Pace): Promise<Item[]> {
  const compare = (a: Item, b: Item): number => compareText(a.key, b.key);
  let runs: Item[][] = [];
  for (let i = 0; i < items.length; i += RUN) {
    runs.push(items.slice(i, i + RUN).sort(compare));
    if (pace.due()) await pace.pause();
  }
  while (runs.length > 1) {
    const merged: Item[][] = [];
    for (let r = 0; r < runs.length; r += 2) {
      const a = runs[r];
      const b = runs[r + 1] ?? [];
      const out: Item[] = [];
      for (let i = 0, j = 0; i < a.length || j < b.length; ) {
        out.push(j === b.length || (i < a.length && compare(a[i], b[j]) <= 0) ? a[i++] : b[j++]);
        if ((out.length & (RUN - 1)) === 0 && pace.due()) await pace.pause();
      }
      merged.push(out);
    }
    runs = merged;
  }
  return runs[0] ?? [];
}

/** What the index has of a file. */
interface Staged {
  mode: number;
  /** The id, when it is not in conflict and its content is staged. */
  oid?: string;
  /** Whether the file is as it was staged, as far as its size and time tell. */
  same: boolean;
  racy: boolean;
  skip: boolean;
}

/** One `add`. */
class Adding {
  private readonly set = new Entries();
  /** Files of the index whose place has been taken in the work tree. */
  private readonly gone: string[] = [];
  /** What cannot be beside the files the call names, if one of them is new. */
  private readonly beside: Removal = { files: [], folders: [] };
  /** The submodules passed so far. Their files are not this repository's. */
  private readonly modules = new Set<string>();
  /** The entry of the index at hand is the first that is not before the file at hand. */
  private more = false;
  private seen = 0;
  private readonly rules: ReturnType<typeof rulesFs>;

  constructor(
    private readonly repo: Repo,
    fs: NodeFsPromises,
    private readonly force: boolean,
    private readonly report: Progress,
    private readonly index: IndexReader | undefined,
  ) {
    this.rules = rulesFs(fs);
  }

  ignored(path: string): Promise<boolean> {
    const { dir, gitdir } = this.repo;
    return git.isIgnored({ fs: this.rules, dir, gitdir, filepath: path });
  }

  /** Whether all in the folder `path` is ignored, so that it need not be looked at. */
  private async ignoredFolder(path: string): Promise<boolean> {
    if (this.force || (this.more && this.index?.isBelow(encoder.encode(`${path}/`)))) return false;
    // A rule for folders only is not found by the folder's name, but by that of a file in it.
    return (await this.ignored(path)) || ((await this.ignored(`${path}/${ANY_NAME}`)) && this.rules.plain);
  }

  async start(): Promise<void> {
    if (this.index !== undefined) this.more = await this.index.next();
  }

  /** Moves the index on to the first entry not before `path`. The ones passed have no file; `within` is whether that matters. */
  private async skipTo(path: Uint8Array, within: boolean): Promise<void> {
    const { index } = this;
    while (index !== undefined && this.more && index.compare(path) < 0) {
      if (index.mode === MODULE) this.modules.add(index.path);
      else if (within) await this.missing(index.path);
      const next = index.next();
      this.more = typeof next === "boolean" ? next : await next;
    }
  }

  /** A file of the index that is not in the work tree stays there, but for one whose place a folder or file has taken. */
  private async missing(path: string): Promise<void> {
    const { env, context, dir } = this.repo;
    const info = await env.fileInfo(`${dir}/${path}`, context);
    if (info.ok) {
      if (info.value.kind === "directory") this.gone.push(path);
      return;
    }
    for (let end = path.lastIndexOf("/"); end > 0; end = path.lastIndexOf("/", end - 1)) {
      const above = await env.fileInfo(`${dir}/${path.slice(0, end)}`, context);
      if (!above.ok) continue;
      if (above.value.kind !== "directory") this.gone.push(path);
      return;
    }
  }

  /** Adds the file or folder `path`, which the call names. */
  async root(path: string, info: FileInfo): Promise<void> {
    // Whatever the index has as a file above it is a folder.
    for (let end = path.indexOf("/"); end > 0; end = path.indexOf("/", end + 1)) this.beside.files.push(path.slice(0, end));
    if (info.kind === "directory") {
      if (path !== "") {
        await this.skipTo(encoder.encode(`${path}/`), false);
        this.beside.files.push(path);
      }
      this.checkModules(path);
      if (!this.modules.has(path) && (path === "" || !(await this.ignoredFolder(path)))) await this.folder(path);
    } else {
      await this.skipTo(encoder.encode(path), false);
      this.checkModules(path);
      this.beside.folders.push(path);
      await this.file(path, info, false);
    }
  }

  private checkModules(path: string): void {
    for (let end = path.indexOf("/"); end > 0; end = path.indexOf("/", end + 1)) {
      const above = path.slice(0, end);
      if (this.modules.has(above)) throw new Error(`${path} is in the submodule ${above}. Add it there.`);
    }
  }

  private async list(path: string): Promise<Item[]> {
    const { env, context, dir, pace } = this.repo;
    const all = must(await env.listDir(path === "" ? dir : `${dir}/${path}`, context));
    return sorted(all.filter(e => e.name !== ".git").map(info => ({ name: info.name, key: info.kind === "directory" ? `${info.name}/` : info.name, info })), pace);
  }

  private async folder(top: string): Promise<void> {
    const { pace } = this.repo;
    const stack = [{ path: top === "" ? "" : `${top}/`, items: await this.list(top), at: 0 }];
    for (let here = stack.at(-1); here !== undefined; here = stack.at(-1)) {
      if (pace.due()) {
        this.report("Looking for changes", this.seen);
        await pace.pause();
      }
      const item = here.items[here.at++];
      if (item === undefined) {
        stack.pop();
        // What is left of the folder in the index has no file: `0` is the byte after `/`.
        await this.skipTo(here.path === "" ? LAST : encoder.encode(`${here.path.slice(0, -1)}0`), true);
        continue;
      }
      const path = here.path + item.name;
      if (item.info.kind !== "directory") {
        this.seen++;
        await this.file(path, item.info, true);
        continue;
      }
      await this.skipTo(encoder.encode(`${path}/`), true);
      if (this.modules.has(path) || (await this.ignoredFolder(path))) continue;
      stack.push({ path: `${path}/`, items: await this.list(path), at: 0 });
    }
  }

  /** What the index has of `path`, moving past it. */
  private async staged(path: Uint8Array, info: FileInfo): Promise<Staged | undefined> {
    const { index } = this;
    let found: Staged | undefined;
    while (index !== undefined && this.more && index.compare(path) === 0) {
      const { stage } = index;
      // In a conflict our side's mode counts first, then that of the base.
      if (found === undefined || stage === 2) {
        const whole = stage === 0 && !index.intentToAdd && index.mode !== MODULE;
        found = {
          mode: index.mode,
          same: whole && index.size === info.size % 2 ** 32 && index.isFrom(info.mtimeMs),
          racy: index.racy,
          skip: index.skip,
          ...(whole ? { oid: hex(index.oid) } : {}),
        };
      }
      const next = index.next();
      this.more = typeof next === "boolean" ? next : await next;
    }
    return found;
  }

  private async file(path: string, info: FileInfo, within: boolean): Promise<void> {
    const bytes = encoder.encode(path);
    await this.skipTo(bytes, within);
    const old = await this.staged(bytes, info);
    if (old?.same && !old.racy) return;
    if (old === undefined && !this.force && (await this.ignored(path))) return;
    const id = await storeFile(this.repo, `${this.repo.dir}/${path}`, info.size);
    if (old?.same && hex(id) === old.oid) return;
    const mode = old !== undefined && (old.mode === LINK || old.mode >> 12 === 0o10) ? old.mode : PLAIN;
    this.set.add(bytes, { mode, size: info.size, mtimeMs: info.mtimeMs, skip: old?.skip }, id);
  }

  async finish(): Promise<void> {
    const { env, context, gitdir, pace } = this.repo;
    // The rest is read to find out that it is sound.
    while (this.more) this.more = await (this.index as IndexReader).next();
    if (this.set.count === 0 && this.gone.length === 0) return;
    const { beside, set } = this;
    const files = [...this.gone, ...(set.count > 0 ? beside.files : [])].filter(f => !this.modules.has(f));
    await updateIndex(env, context, gitdir, pace, set, { files, folders: set.count > 0 ? beside.folders : [] });
  }
}

/** After every path. */
const LAST = new Uint8Array([0xff]);

/**
 * Stages the files `paths` name, and what is in the folders they name. The mode a file is staged with stays, as this file
 * system has no executables and no symbolic links: one is a file that holds its target. Files that are gone stay staged,
 * and so does a submodule. Only for a turn on the repository (`repoTurns`).
 */
export async function addPaths(repo: Repo, fs: NodeFsPromises, paths: unknown[], options: { force: boolean }, report: Progress): Promise<void> {
  const { env, context, dir, gitdir, pace } = repo;
  const index = await IndexReader.open(env, context, gitdir, pace);
  try {
    const adding = new Adding(repo, fs, options.force, report, index);
    const roots: { path: string; key: string; info: FileInfo }[] = [];
    const lost: string[] = [];
    for (const given of paths) {
      const path = pathInTree(dir, given);
      if (path === undefined) continue;
      const info = await env.fileInfo(path === "" ? dir : `${dir}/${path}`, context);
      if (info.ok) roots.push({ path, key: info.value.kind === "directory" && path !== "" ? `${path}/` : path, info: info.value });
      else if (info.error.code !== "not_found" && info.error.code !== "not_directory") must(info);
      else if (options.force || !(await adding.ignored(path))) lost.push(path);
    }
    if (lost.length > 0) throw new git.Errors.NotFoundError(lost.join(", "));
    roots.sort((a, b) => compareText(a.key, b.key));
    await adding.start();
    let last: string | undefined;
    for (const { path, key, info } of roots) {
      // What is in a folder that was just added, or named twice.
      if (last !== undefined && (key === last || ((last === "" || last.endsWith("/")) && key.startsWith(last)))) continue;
      last = key;
      await adding.root(path, info);
    }
    await adding.finish();
  } finally {
    await index?.close();
  }
}

/**
 * An index that has only the file `path` of the repository's, if it does, for isomorphic-git's `status` of that file. It
 * reads a file whose time is not that of the index into memory, so one over `MAX_READ` is looked at here, and the index
 * says what it has. `changed` is whether that is not what is staged.
 */
export async function onlyPath(repo: Repo, path: string): Promise<{ index: Uint8Array; changed: boolean }> {
  const { env, context, dir, gitdir, pace } = repo;
  const want = encoder.encode(path);
  const parts: Uint8Array[] = [];
  let extended = false;
  let whole = false;
  let same = false;
  let changed = false;
  const info = await env.fileInfo(`${dir}/${path}`, context);
  await eachEntry(env, context, gitdir, pace, e => {
    if (e.compare(want) !== 0) return;
    parts.push(e.bytes());
    if (e.extended) extended = true;
    if (e.stage === 0 && !e.intentToAdd) whole = true;
    same = info.ok && !e.racy && e.size === info.value.size % 2 ** 32 && e.isFrom(info.value.mtimeMs);
  });
  if (info.ok && info.value.kind !== "directory" && info.value.size > MAX_READ && whole) {
    const [entry] = parts;
    if (!same) {
      const id = await fileId(repo, `${dir}/${path}`, info.value.size);
      changed = hex(id) !== hex(entry.subarray(40, 60));
      entry.set(id, 40);
    }
    // All it compares, as the file layer's `stat` gives it: another git leaves other numbers (`encodeEntry`).
    const v = new DataView(entry.buffer, entry.byteOffset);
    const { seconds, nanos } = split(info.value.mtimeMs);
    for (const [at, n] of [[0, seconds], [4, nanos], [8, seconds], [12, nanos], [20, 0], [28, 1], [32, 1], [36, info.value.size]]) v.setUint32(at, n);
  }
  return { index: smallIndex(parts, extended), changed };
}

/** The functions of isomorphic-git that `addKeepingSymlinks` uses. */
interface IsoGit {
  add(options: any): Promise<unknown>;
  walk(options: any): Promise<any>;
  updateIndex(options: any): Promise<unknown>;
  STAGE(): unknown;
}

/** The index's blob entries, as path to [mode, oid]. */
async function stagedBlobs(iso: IsoGit, options: Record<string, any>): Promise<Map<string, [number, string]>> {
  const { fs, dir, gitdir, cache } = options;
  const entries: [string, number, string][] = await iso.walk({
    fs,
    dir,
    gitdir,
    cache,
    trees: [iso.STAGE()],
    map: async (filepath: string, [entry]: any[]) => {
      if (!entry || (await entry.type()) !== "blob") return undefined;
      return [filepath, await entry.mode(), await entry.oid()];
    },
  });
  return new Map(entries.map(([p, mode, oid]) => [p, [mode, oid]]));
}

/**
 * isomorphic-git's `add` with `options`, for a repository whose line endings it converts, keeping the symlink mode
 * (120000) of every path the index had as a symlink: the file system here has no symlinks, so isomorphic-git would stage
 * such a path as a regular file.
 */
export async function addKeepingSymlinks(iso: IsoGit, options: Record<string, any>): Promise<unknown> {
  const before = await stagedBlobs(iso, options);
  const links = [...before].filter(([, [mode]]) => mode === LINK).map(([p]) => p);
  const result = await iso.add(options);
  if (links.length === 0) return result;
  const after = await stagedBlobs(iso, options);
  const { fs, dir, gitdir, cache } = options;
  for (const filepath of links) {
    const now = after.get(filepath);
    if (now === undefined || now[0] === LINK) continue;
    await iso.updateIndex({ fs, dir, gitdir, cache, filepath, oid: now[1], mode: LINK });
  }
  return result;
}
