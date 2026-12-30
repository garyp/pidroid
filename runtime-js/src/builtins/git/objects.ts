// Reads a repository's objects from its packs and its loose files (https://git-scm.com/docs/pack-format), without
// holding a pack or its index in memory.
import { withoutAbortSignal, type Context } from "@earendil-works/chord/context";
import type { ExecutionEnv } from "@earendil-works/pi-durable/env";
import git from "isomorphic-git";
import { Hasher, Inflater } from "pidroid:bytes";
import { applyDelta, checkMade, deltaResult, streamDelta } from "./delta.ts";
import { headerAt, inflateTo, inflateWhole, OFS_DELTA, PackError, PIECE, REF_DELTA, TYPES, type Sink } from "./entries.ts";
import { BASE_CACHE_MAX, baseCache, isShared, must, openBase, Output, Pages } from "./files.ts";
import type { Pace } from "./pace.ts";
import { hex, IN_MEMORY } from "./receive.ts";

declare const Buffer: { from(b: ArrayBufferLike, at: number, length: number): Uint8Array };

/** The largest object `read` gives. */
export const MAX_READ = 32 << 20;
/** Git makes no longer chain of deltas. */
const MAX_DEPTH = 4096;
/** What the objects kept for the deltas on them take, and the largest one kept. */
const KEPT_MAX = 8 << 20;
const KEPT_ONE = 1 << 20;
/** How many packs and how many indexes are open at once, and their page caches: 16 MiB in all. */
const PACKS_OPEN = 4;
const PACK_PAGE = 64 << 10;
const PACK_PAGES = 48;
const INDEXES_OPEN = 16;
const INDEX_PAGE = 16 << 10;
const INDEX_PAGES = 16;
/** An index's header and its table of counts by first byte. */
const INDEX_HEAD = 8 + 1024;
/** More than the size of a pack: `locate` gives the number of a pack times this, plus an offset in it. */
const PACK_SPAN = 2 ** 42;
/** The most matches an ambiguous short id is answered with. */
const MAX_MATCHES = 20;

/** The tree with no entries, which git knows without it being stored. */
const EMPTY_TREE = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/** An object over `MAX_READ`. */
export class ObjectTooLarge extends Error {
  constructor(readonly oid: string) {
    super(`A file in the repository is over ${MAX_READ >> 20} MB, too large for PiDroid to read.`);
  }
}

/** Is told an object's type and size, and gives back what takes its bytes. */
type Start = (type: string, size: number) => Sink;

interface Pack {
  /** The path without the ending. */
  path: string;
  /** Its place in the order of the packs, for `locate`. */
  number: number;
  /** How many of its ids start with a byte up to this one. Read with the first look into it. */
  counts?: Uint32Array;
}

interface Place {
  pack: Pack;
  at: number;
}

/** Files kept open for reading, up to `most`; the one used longest ago closes first. */
class OpenFiles {
  private readonly open = new Map<string, Pages>();
  constructor(
    private readonly env: ExecutionEnv,
    private readonly context: Context,
    private readonly most: number,
    private readonly page: number,
    private readonly pages: number,
  ) {}

  async get(path: string): Promise<Pages> {
    let file = this.open.get(path);
    if (file !== undefined) {
      this.open.delete(path);
    } else {
      for (const [other, old] of this.open) {
        if (this.open.size < this.most) break;
        this.open.delete(other);
        await old.close();
      }
      file = await Pages.open(this.env, path, this.context, this.page, this.pages);
    }
    this.open.set(path, file);
    return file;
  }

  async close(): Promise<void> {
    const files = [...this.open.values()];
    this.open.clear();
    for (const file of files) await file.close();
  }
}

const bytesOf = (oid: string): Uint8Array => {
  const b = new Uint8Array(20);
  for (let i = 0; i < 20; i++) b[i] = Number.parseInt(oid.slice(i * 2, i * 2 + 2), 16);
  return b;
};

/** The objects of one repository. One call is worked on at a time, so many at once hold no more memory than one. */
export class ObjectStore {
  private packs: Pack[] = [];
  private numbered = 0;
  private readonly z = new Inflater();
  private readonly packFiles: OpenFiles;
  private readonly indexFiles: OpenFiles;
  /** Objects by where they are, that others are deltas on. */
  private readonly kept = new Map<string, { type: string; bytes: Uint8Array }>();
  private keptBytes = 0;
  private before: Promise<unknown> = Promise.resolve();
  private closed = false;

  private constructor(
    private readonly env: ExecutionEnv,
    private readonly context: Context,
    private readonly gitdir: string,
    private readonly pace: Pace,
    private readonly room: () => Promise<void> | undefined,
  ) {
    // An open reader in /shared holds its whole file.
    const few = isShared(gitdir);
    this.packFiles = new OpenFiles(env, context, few ? 1 : PACKS_OPEN, PACK_PAGE, PACK_PAGES);
    this.indexFiles = new OpenFiles(env, context, few ? 1 : INDEXES_OPEN, INDEX_PAGE, INDEX_PAGES);
  }

  /** `room` is waited for before each object is read: it says when there is memory for one more. */
  static async open(env: ExecutionEnv, context: Context, gitdir: string, pace: Pace, room: () => Promise<void> | undefined = () => undefined): Promise<ObjectStore> {
    const store = new ObjectStore(env, context, gitdir, pace, room);
    try {
      await store.list();
    } catch (e) {
      store.z.close();
      throw e;
    }
    return store;
  }

  /** Runs `job` after those before it. */
  private turn<T>(job: () => Promise<T>): Promise<T> {
    const mine = this.before.then(() => {
      if (this.closed) throw new Error("The repository is closed.");
      return job();
    });
    this.before = mine.catch(() => {});
    return mine;
  }

  has(oid: string): Promise<boolean> {
    return this.turn(async () => (await this.find(bytesOf(oid))) !== undefined || this.isLoose(oid));
  }

  /** The object `oid`, up to `MAX_READ`, as isomorphic-git's own reader gives it. Its bytes are only to be read. */
  read(oid: string): Promise<{ format: "content"; type: string; object: Uint8Array }> {
    return this.turn(async () => {
      await this.room();
      let type = "";
      let bytes = new Uint8Array(0);
      let n = 0;
      const whole = await this.make(oid, (t, size) => {
        if (size > MAX_READ) throw new ObjectTooLarge(oid);
        type = t;
        bytes = new Uint8Array(size);
        return b => {
          bytes.set(b, n);
          n += b.length;
          return undefined;
        };
      });
      const object = whole?.bytes ?? bytes;
      return { format: "content", type: whole?.type ?? type, object: Buffer.from(object.buffer, object.byteOffset, object.length) };
    });
  }

  /**
   * Gives the object `oid`, of any size, to what `start` makes for its type and size. A `place` that `locate` gave for it
   * saves looking it up again.
   */
  stream(oid: string, start: Start, place = -1): Promise<void> {
    return this.turn(async () => {
      const whole = await this.make(oid, start, place);
      if (whole !== undefined) await start(whole.type, whole.bytes.length)(whole.bytes);
    });
  }

  /** The size of the object `oid`, without making it. */
  size(oid: string): Promise<number> {
    return this.turn(async () => {
      const place = await this.find(bytesOf(oid));
      let size = 0;
      if (place === undefined) {
        // Told of the size, it reads no more.
        const known = new Error();
        await this.fromLoose(oid, (_, n) => {
          size = n;
          throw known;
        }).catch(e => {
          if (e !== known) throw e;
        });
        return size;
      }
      const file = await this.packFiles.get(`${place.pack.path}.pack`);
      const header = await headerAt(file, place.at);
      if (header.type < OFS_DELTA) return header.size;
      const at = place.at + header.end;
      const raw = await file.read(at, Math.min(file.size, at + 256));
      this.z.reset();
      // A delta starts with the size of its base, and then that of its result.
      const b = this.z.push(raw, 0, raw.length, 32);
      let p = 0;
      for (let number = 0; number < 2; number++) {
        size = 0;
        for (let m = 1, c = 128; c & 128; m *= 128) {
          if (p === b.length) throw new PackError("a delta is cut off");
          c = b[p++];
          size += (c & 127) * m;
        }
      }
      return size;
    });
  }

  /** A number that orders packed objects as they are stored; -1 for one that is loose or missing. */
  locate(oid: Uint8Array): Promise<number> {
    return this.turn(async () => {
      const place = await this.find(oid);
      return place === undefined ? -1 : place.pack.number * PACK_SPAN + place.at;
    });
  }

  /** The one object whose id starts with `prefix`. */
  expand(prefix: string): Promise<string> {
    return this.turn(async () => {
      const found = new Set<string>();
      if (/^[0-9a-f]{2,40}$/.test(prefix)) {
        await this.list();
        const from = bytesOf(prefix.padEnd(40, "0"));
        for (const pack of this.packs) await this.matches(pack, from, prefix, found);
        const loose = await this.env.listDir(`${this.gitdir}/objects/${prefix.slice(0, 2)}`, this.context);
        if (loose.ok) {
          for (const e of loose.value) {
            const oid = prefix.slice(0, 2) + e.name;
            if (found.size < MAX_MATCHES && oid.length === 40 && oid.startsWith(prefix)) found.add(oid);
          }
        } else if (loose.error.code !== "not_found") must(loose);
      }
      const [first] = found;
      if (first === undefined) throw new git.Errors.NotFoundError(`an object matching "${prefix}"`);
      if (found.size > 1) throw new git.Errors.AmbiguousError("oids", prefix, [...found]);
      return first;
    });
  }

  /** Closes its files, after the calls already made. */
  async close(): Promise<void> {
    await this.before;
    if (this.closed) return;
    this.closed = true;
    this.z.close();
    await this.packFiles.close();
    await this.indexFiles.close();
  }

  /** Reads which packs there are; whether one is new. A pack without its index is not complete. */
  private async list(): Promise<boolean> {
    const dir = `${this.gitdir}/objects/pack`;
    const listed = await this.env.listDir(dir, this.context);
    if (!listed.ok && (listed.error.code === "not_found" || listed.error.code === "not_directory")) return false;
    const names = new Set(must(listed).map(e => e.name));
    const known = new Map(this.packs.map(p => [p.path, p]));
    let added = false;
    this.packs = [];
    for (const name of names) {
      if (!name.endsWith(".idx") || !names.has(`${name.slice(0, -4)}.pack`)) continue;
      const path = `${dir}/${name.slice(0, -4)}`;
      let pack = known.get(path);
      if (pack === undefined) {
        added = true;
        pack = { path, number: this.numbered++ };
      }
      this.packs.push(pack);
    }
    return added;
  }

  /** Where the object is packed. A pack that came since the last look is found too. */
  private async find(oid: Uint8Array): Promise<Place | undefined> {
    const place = await this.findListed(oid);
    if (place !== undefined || (await this.isLoose(hex(oid)))) return place;
    return (await this.list()) ? this.findListed(oid) : undefined;
  }

  private async findListed(oid: Uint8Array): Promise<Place | undefined> {
    for (const pack of this.packs) {
      const at = await this.findIn(pack, oid);
      if (at === undefined) continue;
      if (pack !== this.packs[0]) {
        // The next object is most likely in the same pack.
        this.packs = [pack, ...this.packs.filter(p => p !== pack)];
      }
      return { pack, at };
    }
    return undefined;
  }

  private async index(pack: Pack): Promise<{ file: Pages; counts: Uint32Array }> {
    const file = await this.indexFiles.get(`${pack.path}.idx`);
    if (pack.counts === undefined) {
      const b = await file.read(0, INDEX_HEAD);
      const v = new DataView(b.buffer, b.byteOffset, b.length);
      if (b.length < INDEX_HEAD || v.getUint32(0) !== 0xff744f63 || v.getUint32(4) !== 2) throw new PackError("the index of a pack has an unknown format");
      const counts = new Uint32Array(256);
      for (let i = 0; i < 256; i++) {
        counts[i] = v.getUint32(8 + i * 4);
        if (i > 0 && counts[i] < counts[i - 1]) throw new PackError("the index of a pack is malformed");
      }
      if (file.size < INDEX_HEAD + counts[255] * 28 + 40) throw new PackError("the index of a pack is cut off");
      pack.counts = counts;
    }
    return { file, counts: pack.counts };
  }

  /** The number of the first id in `pack` that is not before `oid`. */
  private async lowerBound(file: Pages, counts: Uint32Array, oid: Uint8Array): Promise<number> {
    let lo = oid[0] === 0 ? 0 : counts[oid[0] - 1];
    let hi = counts[oid[0]];
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      const b = await this.idAt(file, mid);
      let i = 0;
      while (i < 20 && b[i] === oid[i]) i++;
      if (i < 20 && b[i] < oid[i]) lo = mid + 1;
      else hi = mid;
    }
    return lo;
  }

  private async idAt(file: Pages, i: number): Promise<Uint8Array> {
    const at = INDEX_HEAD + i * 20;
    return file.peek(at, at + 20) ?? (await file.read(at, at + 20));
  }

  /** The offset of the object `oid` in `pack`. */
  private async findIn(pack: Pack, oid: Uint8Array): Promise<number | undefined> {
    // Most packs of many are ruled out without a read.
    const c = pack.counts;
    if (c !== undefined && c[oid[0]] === (oid[0] === 0 ? 0 : c[oid[0] - 1])) return undefined;
    const { file, counts } = await this.index(pack);
    const i = await this.lowerBound(file, counts, oid);
    const total = counts[255];
    if (i >= total) return undefined;
    const b = await this.idAt(file, i);
    for (let k = 0; k < 20; k++) if (b[k] !== oid[k]) return undefined;
    const number = async (at: number): Promise<number> => {
      const v = await file.read(at, at + 4);
      if (v.length < 4) throw new PackError("the index of a pack is cut off");
      return v[0] * 0x1000000 + ((v[1] << 16) | (v[2] << 8) | v[3]);
    };
    const at = await number(INDEX_HEAD + total * 24 + i * 4);
    if (at < 2 ** 31) return at;
    const far = INDEX_HEAD + total * 28 + (at - 2 ** 31) * 8;
    return (await number(far)) * 2 ** 32 + (await number(far + 4));
  }

  /** Adds the ids in `pack` that start with `prefix` to `found`. */
  private async matches(pack: Pack, from: Uint8Array, prefix: string, found: Set<string>): Promise<void> {
    const { file, counts } = await this.index(pack);
    for (let i = await this.lowerBound(file, counts, from); i < counts[255] && found.size < MAX_MATCHES; i++) {
      const oid = hex(await this.idAt(file, i));
      if (!oid.startsWith(prefix)) return;
      found.add(oid);
    }
  }

  private loosePath(oid: string): string {
    return `${this.gitdir}/objects/${oid.slice(0, 2)}/${oid.slice(2)}`;
  }

  private async isLoose(oid: string): Promise<boolean> {
    return must(await this.env.exists(this.loosePath(oid), this.context));
  }

  /** The object `oid`: given back when it was made in memory, and else to what `start` makes. */
  private async make(oid: string, start: Start, known = -1): Promise<{ type: string; bytes: Uint8Array } | undefined> {
    if (oid === EMPTY_TREE) return { type: "tree", bytes: new Uint8Array(0) };
    if (this.pace.due()) await this.pace.pause();
    if (known >= 0) {
      const pack = this.packs.find(p => p.number === Math.floor(known / PACK_SPAN));
      if (pack !== undefined) return this.fromPack({ pack, at: known % PACK_SPAN }, start);
    }
    const place = /^[0-9a-f]{40}$/.test(oid) ? await this.find(bytesOf(oid)) : undefined;
    if (place !== undefined) return this.fromPack(place, start);
    if (!(await this.isLoose(oid))) throw new git.Errors.NotFoundError(oid);
    await this.fromLoose(oid, start);
    return undefined;
  }

  /** Gives the loose object `oid` to what `start` makes, and checks that its bytes are those its id names. */
  private async fromLoose(oid: string, start: Start): Promise<void> {
    const { z, pace } = this;
    const damaged = (): PackError => new PackError(`object ${oid} is damaged`);
    const file = await Pages.open(this.env, this.loosePath(oid), this.context, 256 << 10, 1);
    try {
      const sum = new Hasher("SHA-1");
      z.reset();
      let sink: Sink | undefined;
      let size = 0;
      let made = 0;
      for (let at = 0; !z.done; ) {
        const raw = await file.read(at, Math.min(file.size, at + (256 << 10)));
        if (raw.length === 0) throw damaged();
        for (let p = 0; ; ) {
          let b = z.push(raw, p, raw.length, PIECE);
          const all = b.length < PIECE;
          p += z.used;
          at += z.used;
          if (z.used === 0 && b.length === 0) throw damaged();
          sum.update(b);
          if (sink === undefined && b.length > 0) {
            // The header is "blob 12" and a zero byte.
            const end = b.indexOf(0);
            const named = end < 0 ? null : /^(commit|tree|blob|tag) (\d{1,15})$/.exec(new TextDecoder().decode(b.subarray(0, Math.min(end, 32))));
            if (named === null) throw damaged();
            size = Number(named[2]);
            sink = start(named[1], size);
            b = b.subarray(end + 1);
          }
          made += b.length;
          if (made > size) throw damaged();
          if (b.length > 0) await sink?.(b);
          if (pace.due()) await pace.pause();
          if (z.done || (p === raw.length && all)) break;
        }
      }
      if (sink === undefined || made !== size || hex(sum.finish()) !== oid) throw damaged();
    } finally {
      await file.close();
    }
  }

  private keep(key: string, type: string, bytes: Uint8Array): void {
    if (bytes.length > KEPT_ONE || this.kept.has(key)) return;
    this.kept.set(key, { type, bytes });
    this.keptBytes += bytes.length;
    for (const [old, { bytes: gone }] of this.kept) {
      if (this.keptBytes <= KEPT_MAX) break;
      this.kept.delete(old);
      this.keptBytes -= gone.length;
    }
  }

  /** The object at `place`: given back when it was made in memory, and else to what `start` makes. */
  private async fromPack({ pack, at }: Place, start: Start): Promise<{ type: string; bytes: Uint8Array } | undefined> {
    const { z, pace } = this;
    const file = await this.packFiles.get(`${pack.path}.pack`);
    const end = file.size - 20;
    const key = (offset: number): string => `${pack.number}:${offset}`;
    /** The deltas from the object down to its base. */
    const deltas: { offset: number; at: number; size: number }[] = [];
    let base: { type: string; size: number; bytes?: Uint8Array; path?: string } | undefined;
    const temporary = new Set<string>();
    /** A new file for an object too large for memory. */
    const output = (): Output => {
      const path = `${this.gitdir}/objects/pack/tmp_object_${Math.random().toString(36).slice(2, 12)}`;
      temporary.add(path);
      return new Output(this.env, path, this.context);
    };
    try {
      for (let offset = at; base === undefined; ) {
        const kept = this.kept.get(key(offset));
        if (kept !== undefined) {
          base = { type: kept.type, size: kept.bytes.length, bytes: kept.bytes };
          break;
        }
        if (offset < 12 || offset >= end) throw new PackError("an object is out of its pack");
        const header = await headerAt(file, offset);
        const { type, size } = header;
        const data = offset + header.end;
        if (type < OFS_DELTA) {
          const name = TYPES[type];
          if (size <= IN_MEMORY) {
            const bytes = await this.inflate(file, data, end, size);
            // Files are seldom the base of what is read next, and trees and commits often are.
            if (deltas.length > 0 || name !== "blob") this.keep(key(offset), name, bytes);
            base = { type: name, size, bytes };
          } else if (deltas.length === 0) {
            await inflateTo(file, data, end, size, start(name, size), z, pace);
            return undefined;
          } else {
            const whole = output();
            await inflateTo(file, data, end, size, piece => whole.add(piece), z, pace);
            await whole.finish();
            base = { type: name, size, path: whole.path };
          }
          break;
        }
        deltas.push({ offset, at: data, size });
        if (deltas.length > MAX_DEPTH) throw new PackError("a delta has no base");
        if (type === REF_DELTA) {
          const found: number | undefined = await this.findIn(pack, header.bytes.slice(header.name, header.name + 20));
          if (found === undefined) throw new PackError("a delta has no base");
          offset = found;
        } else offset -= header.back;
      }
      for (let i = deltas.length - 1; i >= 0; i--) {
        const { offset, at: data, size: deltaSize } = deltas[i];
        const type: string = base.type;
        if (base.bytes !== undefined && deltaSize <= IN_MEMORY) {
          const delta = await this.inflate(file, data, end, deltaSize);
          const size = deltaResult(delta, base.size);
          checkMade(size);
          if (size <= IN_MEMORY) {
            const bytes = await applyDelta(base.bytes, delta, pace);
            if (i > 0 || type !== "blob") this.keep(key(offset), type, bytes);
            base = { type, size, bytes };
            continue;
          }
        }
        const from = base.path === undefined ? undefined : await openBase(this.env, base.path, this.context, baseCache(base.size, BASE_CACHE_MAX));
        const whole = i > 0 ? output() : undefined;
        let size = 0;
        try {
          await streamDelta({ pack: file, at: data, end, size: deltaSize }, { ...base, file: from }, total => {
            size = total;
            return whole === undefined ? start(type, total) : b => whole.add(b);
          }, z, pace);
        } finally {
          await from?.close();
        }
        if (whole === undefined) return undefined;
        await whole.finish();
        // Its base is of no more use: so with a long chain of deltas no more than two objects are on storage at once.
        if (base.path !== undefined) {
          must(await this.env.remove(base.path, { force: true }, this.context));
          temporary.delete(base.path);
        }
        base = { type, size, path: whole.path };
      }
      return { type: base.type, bytes: base.bytes as Uint8Array };
    } finally {
      const context = withoutAbortSignal(this.context);
      for (const path of temporary) await this.env.remove(path, { force: true }, context);
    }
  }

  /** The `size` bytes of the entry data at `at`, whose end is somewhere before `end`. */
  private async inflate(file: Pages, at: number, end: number, size: number): Promise<Uint8Array> {
    // Deflate makes data at most slightly longer, so no more than this is read, unless it was made in an odd way.
    const near = at + size + (size >> 8) + 64;
    if (near >= end) return inflateWhole(file, at, end, size, this.z, this.pace);
    try {
      return await inflateWhole(file, at, near, size, this.z, this.pace);
    } catch (e) {
      if (!(e instanceof PackError)) throw e;
      return inflateWhole(file, at, end, size, this.z, this.pace);
    }
  }
}
