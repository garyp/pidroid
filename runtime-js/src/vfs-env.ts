// Durable's ExecutionEnv over the Rust VFS (core/pidroid-core/src/vfs): every file operation is a
// `vfs_*` host call on an absolute VFS path, answering Durable's `Result` shape with a
// `FileErrorCode`. Readers of text, lines and directories are built here; `exec` is unsupported
// in v1, and `watch` runs in Rust (`VfsWatcher`): OS events, or polling as the fallback.
import type { Context } from "@earendil-works/chord/context";
import {
  ExecutionError,
  FileError,
  LineScanner,
  StreamDecoder,
  err,
  ok,
  type BinaryReader,
  type DirReader,
  type ExecutionEnv,
  type FileChange,
  type FileErrorCode,
  type FileInfo,
  type FileListing,
  type FileWatcher,
  type LineScan,
  type ListFilesOptions,
  type Result,
  type ShellExecOptions,
  type ShellExecResult,
  type TextLine,
  type TextLineReader,
  type WatchTarget,
} from "@earendil-works/pi-durable/env";
import { callOf } from "./approvals.ts";
import { hostCall, hostCallUntil } from "./host.ts";

/** Bytes per `vfs_reader_read` of the text, line and scan readers. */
const CHUNK = 64 * 1024;
/**
 * Most bytes one host call carries in its buffers (Rust's `MAX_CALL_BYTES`): the size of a piece, not of a file. A
 * `writeFile` of no more than this is one `vfs_write`.
 */
const MAX_CALL_BYTES = 32 << 20;
/** Bytes per host call of a file read or written in pieces: each is held twice for a moment, here and in Rust. */
const PIECE = 4 << 20;

/** Bytes that running `readTextFile` calls will still take for their text, so that they do not count on the same room. */
let promisedText = 0;

/**
 * Whether the runtime's heap has room for `bytes` more and some to go on with (`heapHasRoom` in
 * core/runtime/src/shims/natives.rs). Outside PiDroid's runtime there is nothing to ask. Allocate at once after asking:
 * nothing else runs in between.
 */
function heapHasRoom(bytes: number): boolean {
  const native = (globalThis as { __native?: { heapHasRoom?(bytes: number): boolean } }).__native;
  return native?.heapHasRoom?.(bytes + promisedText) ?? true;
}

type HostResult<T> = { ok: true; value: T } | { ok: false; error: { code: FileErrorCode; message: string } };

function aborted(context: Context, path?: string): Result<never, FileError> | undefined {
  return context.abortSignal?.aborted ? err(new FileError("aborted", "aborted", path)) : undefined;
}

/**
 * Calls VFS host function `name`; an aborted `context` gives `aborted` without calling it, and one aborted while the
 * call waits (on an approval card, plan 2c Task 4) gives `aborted` at once.
 */
async function vfs<T>(name: string, args: Record<string, unknown>, context: Context, path?: string): Promise<Result<T, FileError>> {
  const stop = aborted(context, path);
  if (stop) return stop;
  let res: HostResult<T>;
  try {
    res = await hostCallUntil<HostResult<T>>(name, args, context.abortSignal);
  } catch (e) {
    const stop = aborted(context, path);
    if (stop) return stop;
    return err(new FileError("unknown", e instanceof Error ? e.message : String(e), path));
  }
  return res.ok ? ok(res.value) : err(new FileError(res.error.code, res.error.message, path));
}

/** `path` with `.` and `..` resolved lexically; `..` stops at `/` for an absolute path. */
function normalize(path: string): string {
  const absolute = path.startsWith("/");
  const parts: string[] = [];
  for (const seg of path.split("/")) {
    if (seg === "" || seg === ".") continue;
    if (seg === ".." && parts.length > 0 && parts[parts.length - 1] !== "..") parts.pop();
    else if (seg !== ".." || !absolute) parts.push(seg);
  }
  const joined = parts.join("/");
  return absolute ? `/${joined}` : joined || ".";
}

/** `path` made absolute against `cwd` and normalized: `VfsExecutionEnv.absolutePath`. */
export function resolveVfsPath(path: string, cwd: string): string {
  return normalize(path.startsWith("/") ? path : `${cwd}/${path}`);
}

const encoder = new TextEncoder();

/** `content` as UTF-8 bytes in pieces of about `PIECE`. A string is encoded a piece at a time. */
function* piecesOf(content: string | Uint8Array): Generator<Uint8Array> {
  for (let at = 0; at < content.length; ) {
    let end = Math.min(at + PIECE, content.length);
    if (typeof content === "string") {
      // The two halves of a surrogate pair are encoded together.
      const last = content.charCodeAt(end - 1);
      if (last >= 0xd800 && last < 0xdc00 && end < content.length) end++;
      yield encoder.encode(content.slice(at, end));
    } else yield content.subarray(at, end);
    at = end;
  }
}

/** `content` as bytes if one host call carries it. A string has at most three bytes for each of its units. */
function whole(content: string | Uint8Array): Uint8Array | undefined {
  if (typeof content !== "string") return content.length <= MAX_CALL_BYTES ? content : undefined;
  if (content.length > MAX_CALL_BYTES) return undefined;
  if (content.length <= MAX_CALL_BYTES / 3) return encoder.encode(content);
  const bytes = encoder.encode(content);
  return bytes.length <= MAX_CALL_BYTES ? bytes : undefined;
}

function closedError(what: string, path: string): Result<never, FileError> {
  return err(new FileError("invalid", `${what} is closed`, path));
}

/** Closes a reader's VFS handle when the reader is garbage-collected without `close` (ruling V3). */
const leakedHandles = new FinalizationRegistry<number>(id => {
  hostCall("vfs_reader_close", { id }).catch(() => {});
});

/** One open VFS binary-reader handle, closed once. */
class Handle {
  closed = false;

  constructor(
    readonly id: number,
    readonly path: string,
  ) {}

  /** Registers `owner`, whose collection closes this handle. */
  track(owner: object): void {
    leakedHandles.register(owner, this.id, this);
  }

  /**
   * Up to `length` bytes at `offset`: Rust returns at most `MAX_CALL_BYTES` per call and may return fewer, so this
   * reads until it has `length` bytes or reaches the end of the file (ruling V4).
   */
  async read(offset: number, length: number, context: Context): Promise<Result<Uint8Array, FileError>> {
    const chunks: Uint8Array[] = [];
    let total = 0;
    while (total < length) {
      const got = await vfs<Uint8Array>("vfs_reader_read", { id: this.id, offset: offset + total, length: Math.min(length - total, MAX_CALL_BYTES) }, context, this.path);
      if (!got.ok) return got;
      if (got.value.length === 0) break;
      chunks.push(got.value);
      total += got.value.length;
    }
    if (chunks.length === 1) return ok(chunks[0]);
    const bytes = new Uint8Array(total);
    let at = 0;
    for (const c of chunks) {
      bytes.set(c, at);
      at += c.length;
    }
    return ok(bytes);
  }

  async close(): Promise<void> {
    if (this.closed) return;
    this.closed = true;
    leakedHandles.unregister(this);
    await hostCall("vfs_reader_close", { id: this.id }).catch(() => {});
  }
}

/** The ways `openFile` opens a file: Node's flags, and `replace`, which leaves the file as it was until the commit. */
export type OpenFlag = "r" | "r+" | "w" | "wx" | "a";

/** Closes a writer whose `VfsFile` was collected without `close`; what it staged is discarded. */
const leakedWriters = new FinalizationRegistry<number>(id => {
  hostCall("vfs_writer_close", { id, commit: false }).catch(() => {});
});

/** A file open for reading or writing at any offset (`openFile`). Its calls never ask for permission. */
export class VfsFile {
  private closed = false;

  constructor(
    private readonly id: number,
    readonly path: string,
    private readonly writes: boolean,
    /** Whether the file at `path` changes only when this is closed with `commit`, as in `/shared`. */
    readonly staged: boolean,
  ) {
    (writes ? leakedWriters : leakedHandles).register(this, id, this);
  }

  info(context: Context): Promise<Result<FileInfo, FileError>> {
    return vfs<FileInfo>("vfs_reader_info", { id: this.id }, context, this.path);
  }

  /** Up to `length` bytes at `offset`, at most `PIECE`; none at the end of the file. */
  read(offset: number, length: number, context: Context): Promise<Result<Uint8Array, FileError>> {
    return vfs<Uint8Array>("vfs_reader_read", { id: this.id, offset, length: Math.min(length, PIECE) }, context, this.path);
  }

  /** Writes all of `data` at `offset`, or at the end when the file was opened with `a`. */
  async write(offset: number, data: Uint8Array, context: Context): Promise<Result<void, FileError>> {
    for (let at = 0; at < data.length; at += PIECE) {
      const done = await vfs<object>("vfs_writer_write", { id: this.id, offset: offset + at, data: data.subarray(at, at + PIECE) }, context, this.path);
      if (!done.ok) return done;
    }
    return ok(undefined);
  }

  /** Closes the file once. `commit` puts what is staged in place; it does nothing when nothing is staged. */
  async close(commit: boolean, context: Context): Promise<Result<void, FileError>> {
    if (this.closed) return ok(undefined);
    this.closed = true;
    (this.writes ? leakedWriters : leakedHandles).unregister(this);
    if (this.writes && commit && this.staged) {
      const done = await vfs<object>("vfs_writer_close", { id: this.id, commit }, context, this.path);
      if (done.ok) return ok(undefined);
      // A call that did not reach Rust left it open.
      await hostCall("vfs_writer_close", { id: this.id, commit: false }).catch(() => {});
      return done;
    }
    await hostCall(this.writes ? "vfs_writer_close" : "vfs_reader_close", { id: this.id }).catch(() => {});
    return ok(undefined);
  }
}

/** `args` naming tool call `call` (ruling O9), or `args` itself when `call` is unset. */
function withCall(args: Record<string, unknown>, call: string | undefined): Record<string, unknown> {
  return call === undefined ? args : { ...args, call };
}

async function openHandle(path: string, noFollow: boolean, call: string | undefined, context: Context): Promise<Result<Handle, FileError>> {
  const opened = await vfs<{ id: number }>("vfs_open_reader", withCall({ path, noFollow }, call), context, path);
  if (!opened.ok) return opened;
  const handle = new Handle(opened.value.id, path);
  const stop = aborted(context, path);
  if (stop) {
    await handle.close();
    return stop;
  }
  return ok(handle);
}

class VfsTextLineReader implements TextLineReader {
  private readonly decoder = new StreamDecoder();
  private offset = 0;
  private buffered = "";
  private ended = false;

  constructor(private readonly handle: Handle) {
    handle.track(this);
  }

  async readLine(context: Context): Promise<Result<TextLine | undefined, FileError>> {
    const stop = aborted(context, this.handle.path);
    if (stop) return stop;
    if (this.handle.closed) return closedError("Text line reader", this.handle.path);
    while (true) {
      const newline = this.buffered.indexOf("\n");
      if (newline !== -1) {
        const text = this.buffered.slice(0, newline);
        this.buffered = this.buffered.slice(newline + 1);
        return ok({ text, terminated: true });
      }
      if (this.ended) {
        if (this.buffered.length === 0) return ok(undefined);
        const text = this.buffered;
        this.buffered = "";
        return ok({ text, terminated: false });
      }
      // Explicit positions: an aborted read can be retried without skipping bytes.
      const chunk = await this.handle.read(this.offset, CHUNK, context);
      if (!chunk.ok) return chunk;
      this.offset += chunk.value.length;
      if (chunk.value.length === 0) {
        this.buffered += this.decoder.decode();
        this.ended = true;
      } else {
        this.buffered += this.decoder.decode(chunk.value);
      }
    }
  }

  async close(_context: Context): Promise<void> {
    this.buffered = "";
    await this.handle.close();
  }
}

class VfsBinaryReader implements BinaryReader {
  constructor(private readonly handle: Handle) {
    handle.track(this);
  }

  private check(context: Context): Result<never, FileError> | undefined {
    return aborted(context, this.handle.path) ?? (this.handle.closed ? closedError("Binary reader", this.handle.path) : undefined);
  }

  async info(context: Context): Promise<Result<FileInfo, FileError>> {
    return this.check(context) ?? vfs<FileInfo>("vfs_reader_info", { id: this.handle.id }, context, this.handle.path);
  }

  async read(offset: number, length: number, context: Context): Promise<Result<Uint8Array, FileError>> {
    const stop = this.check(context);
    if (stop) return stop;
    if (!Number.isSafeInteger(offset) || offset < 0 || !Number.isSafeInteger(length) || length < 0) {
      return err(new FileError("invalid", "Offset and length must be non-negative safe integers", this.handle.path));
    }
    return this.handle.read(offset, length, context);
  }

  async scanLines(options: { startLine: number; endLine?: number }, context: Context): Promise<Result<LineScan, FileError>> {
    const stop = this.check(context);
    if (stop) return stop;
    let scanner: LineScanner;
    try {
      scanner = new LineScanner(options.startLine, options.endLine);
    } catch {
      return err(new FileError("invalid", "Invalid line range", this.handle.path));
    }
    for (let position = 0; ; ) {
      const chunk = await this.handle.read(position, CHUNK, context);
      if (!chunk.ok) return chunk;
      if (chunk.value.length === 0) return ok(scanner.finish());
      scanner.push(chunk.value);
      position += chunk.value.length;
    }
  }

  async close(_context: Context): Promise<void> {
    await this.handle.close();
  }
}

/** Pages of one `vfs_list` listing, taken at the first `next` (ruling S2). */
class VfsDirReader implements DirReader {
  private entries: FileInfo[] | undefined;
  private closed = false;

  constructor(
    private readonly path: string,
    private readonly call: string | undefined,
  ) {}

  async next(maxEntries: number, context: Context): Promise<Result<{ entries: FileInfo[]; done: boolean }, FileError>> {
    const stop = aborted(context, this.path);
    if (stop) return stop;
    if (this.closed) return closedError("Directory reader", this.path);
    if (!Number.isSafeInteger(maxEntries) || maxEntries <= 0) {
      return err(new FileError("invalid", "maxEntries must be a positive safe integer", this.path));
    }
    if (this.entries === undefined) {
      const listed = await vfs<FileInfo[]>("vfs_list", withCall({ path: this.path }, this.call), context, this.path);
      if (!listed.ok) return listed;
      this.entries = listed.value;
    }
    const page = this.entries.splice(0, maxEntries);
    return ok({ entries: page, done: this.entries.length === 0 });
  }

  async close(_context: Context): Promise<void> {
    this.closed = true;
    this.entries = undefined;
  }
}

type WireChange = { kind: "paths"; paths: string[] } | { kind: "overflow" } | { kind: "failed"; error: { code: FileErrorCode; message: string } };

/**
 * Loops `vfs_watch_next` (which waits in Rust for OS events, or polls every 200 ms) and reports each change. `stop` ends the watch in Rust
 * and resolves only once the loop has ended, so no `onChange` call starts after it.
 */
class VfsWatcher implements FileWatcher {
  private stopped = false;
  private readonly loop: Promise<void>;

  /** The mode in effect: Rust reports a later switch from `native` to `polling` in a `vfs_watch_next` answer. */
  mode: "native" | "polling";

  constructor(
    private readonly id: number,
    mode: "native" | "polling",
    private readonly onChange: (change: FileChange) => void,
  ) {
    this.mode = mode;
    this.loop = this.run();
  }

  private async run(): Promise<void> {
    while (!this.stopped) {
      let next: HostResult<{ changes?: WireChange[]; stopped?: boolean; mode?: "polling" }>;
      try {
        next = await hostCall<typeof next>("vfs_watch_next", { id: this.id });
      } catch (e) {
        next = { ok: false, error: { code: "unknown", message: e instanceof Error ? e.message : String(e) } };
      }
      if (!next.ok) {
        // The watch cannot go on: report it, and end it in Rust too.
        this.report({ kind: "failed", error: new FileError(next.error.code, next.error.message) });
        await hostCall("vfs_watch_stop", { id: this.id }).catch(() => {});
        return;
      }
      if (next.value.stopped) return;
      if (next.value.mode !== undefined) this.mode = next.value.mode;
      for (const change of next.value.changes ?? []) {
        if (change.kind === "failed") {
          // Rust has already ended the watch; nothing follows a failure.
          this.report({ kind: "failed", error: new FileError(change.error.code, change.error.message) });
          return;
        }
        this.report(change);
      }
    }
  }

  private report(change: FileChange): void {
    if (this.stopped) return;
    try {
      this.onChange(change);
    } catch {
      // A throwing callback does not end the watch.
    }
  }

  async stop(_context: Context): Promise<void> {
    if (!this.stopped) {
      this.stopped = true;
      await hostCall("vfs_watch_stop", { id: this.id }).catch(() => {});
    }
    await this.loop;
  }
}

/** `vfs_grep_file` options: at most `maxMatches` (0–1,000; 0 asks only whether one exists) matches, `context` lines (≤ 100) around each. */
export type GrepFileOptions = {
  pattern: string;
  ignoreCase?: boolean;
  literal?: boolean;
  context?: number;
  maxMatches: number;
  /** Most UTF-8 bytes of line text returned (at most 64 KiB); lines past it are counted, not returned. */
  maxBytes?: number;
};

/**
 * One line `vfs_grep_file` returns: 1-based, a match or context. `text` holds at most 500 characters of the line:
 * `cut` when the line goes on after it, `cutStart` when the line starts before it (a match the head does not reach).
 */
export type GrepFileLine = { line: number; text: string; match: boolean; cut: boolean; cutStart?: boolean };

/**
 * What `vfs_grep_file` found: the file skipped (`binary`; `large`, a `/shared` file over 32 MiB; or `busy`, a `/shared`
 * file there was no room to read beside other reads), or the lines, the
 * match count, whether more matches follow, whether lines past `maxBytes` were left out, and `longLine`, the first
 * line over 32 MiB, which was not searched (the rest of the file was).
 */
export type GrepFileResult =
  | { skipped: "large" | "binary" | "busy" }
  | { lines: GrepFileLine[]; matches: number; more: boolean; bytesCut: boolean; longLine?: number };

/**
 * Durable's `FileListing`, and what the walk left out: `count` folders and files, the first of them named in `files`
 * (`path` relative to the listed folder, `.` for that folder itself), each `unreadable` or with a `name` that is not
 * UTF-8. Absent when nothing was left out.
 */
export type PiDroidListing = FileListing & {
  notSearched?: { count: number; files: { path: string; reason: "unreadable" | "name" }[] };
};

/**
 * What a tool call's environment has beyond Durable's `ExecutionEnv`: searching one file and matching globs in Rust,
 * and `listFiles` with a `glob`.
 */
export type SearchEnv = ExecutionEnv & Pick<VfsExecutionEnv, "grepFile" | "globMatch" | "listFiles">;

export class VfsExecutionEnv implements ExecutionEnv {
  readonly id = "pidroid-vfs";
  cwd: string;
  /** Temporary files and directories this environment created, removed by `cleanup`. */
  private readonly temps = new Set<string>();

  /**
   * @param call The lease token of the tool call this environment serves, from `vfsEnv`: every path-taking `vfs_*`
   * call names it, so that call's leases cover it in Rust (ruling O9). Unset, host calls name no call.
   */
  constructor(
    cwd: string,
    readonly call?: string,
  ) {
    this.cwd = cwd;
  }

  /** Calls VFS host function `name` with `args`, naming this environment's tool call. */
  private host<T>(name: string, args: Record<string, unknown>, context: Context, path?: string): Promise<Result<T, FileError>> {
    return vfs<T>(name, withCall(args, this.call), context, path);
  }

  private resolve(path: string): string {
    return resolveVfsPath(path, this.cwd);
  }

  async absolutePath(path: string, _context: Context): Promise<Result<string, FileError>> {
    return ok(this.resolve(path));
  }

  async joinPath(parts: string[], _context: Context): Promise<Result<string, FileError>> {
    return ok(normalize(parts.filter(p => p !== "").join("/") || "."));
  }

  readTextFile(path: string, context: Context): Promise<Result<string, FileError>> {
    return this.readWhole(path, true, context);
  }

  async openTextLineReader(path: string, context: Context): Promise<Result<TextLineReader, FileError>> {
    const handle = await openHandle(this.resolve(path), false, this.call, context);
    return handle.ok ? ok(new VfsTextLineReader(handle.value)) : handle;
  }

  async readTextLines(path: string, options: { maxLines?: number } | undefined, context: Context): Promise<Result<string[], FileError>> {
    if (options?.maxLines !== undefined && options.maxLines <= 0) return ok([]);
    const opened = await this.openTextLineReader(path, context);
    if (!opened.ok) return opened;
    const lines: string[] = [];
    try {
      while (options?.maxLines === undefined || lines.length < options.maxLines) {
        const line = await opened.value.readLine(context);
        if (!line.ok) return line;
        if (line.value === undefined) break;
        lines.push(line.value.text);
      }
      return ok(lines);
    } finally {
      await opened.value.close(context);
    }
  }

  readBinaryFile(path: string, context: Context): Promise<Result<Uint8Array, FileError>> {
    return this.readWhole(path, false, context);
  }

  /**
   * The whole file, through a binary reader, in pieces past `PIECE`. The heap is asked for room before any byte is
   * read, for the text too when `text` is set, so a file too large for memory is an error and not a runtime that ends. A
   * file that grows meanwhile is read up to the size it had.
   */
  private readWhole(path: string, text: false, context: Context): Promise<Result<Uint8Array, FileError>>;
  private readWhole(path: string, text: true, context: Context): Promise<Result<string, FileError>>;
  private async readWhole(path: string, text: boolean, context: Context): Promise<Result<Uint8Array | string, FileError>> {
    const opened = await openHandle(this.resolve(path), false, this.call, context);
    if (!opened.ok) return opened;
    const handle = opened.value;
    try {
      const info = await this.host<FileInfo>("vfs_reader_info", { id: handle.id }, context, handle.path);
      if (!info.ok) return info;
      const size = info.value.size;
      // Text that is not Latin-1 takes two bytes a character.
      const forText = text ? 2 * size : 0;
      if (size > PIECE && !heapHasRoom(size + forText)) {
        return err(new FileError("invalid", `${handle.path} is ${Math.ceil(size / 1e6)} MB, more than fits in memory. Read it in parts.`, handle.path));
      }
      promisedText += forText;
      try {
        let bytes: Uint8Array;
        if (size <= PIECE) {
          const got = await handle.read(0, size, context);
          if (!got.ok) return got;
          bytes = got.value;
        } else {
          bytes = new Uint8Array(size);
          let at = 0;
          while (at < size) {
            const got = await handle.read(at, Math.min(PIECE, size - at), context);
            if (!got.ok) return got;
            if (got.value.length === 0) break;
            bytes.set(got.value, at);
            at += got.value.length;
          }
          if (at < size) bytes = bytes.slice(0, at);
        }
        // As Node's `readFile(…, "utf8")`: a byte-order mark is kept.
        return ok(text ? new TextDecoder("utf-8", { ignoreBOM: true }).decode(bytes) : bytes);
      } finally {
        promisedText -= forText;
      }
    } finally {
      await handle.close();
    }
  }

  /**
   * Opens a file with one of Node's flags, for reading or writing at any offset. This is the one place that asks for
   * permission: `write`, with `read` for `r+` (Rust `vfs_open_writer`), or `read` for `r`.
   */
  openFile(path: string, flag: OpenFlag, context: Context): Promise<Result<VfsFile, FileError>> {
    return this.openAs(this.resolve(path), flag, context);
  }

  private async openAs(path: string, flag: OpenFlag | "replace", context: Context): Promise<Result<VfsFile, FileError>> {
    const reads = flag === "r";
    const opened = await this.host<{ id: number; staged?: boolean }>(reads ? "vfs_open_reader" : "vfs_open_writer", reads ? { path } : { path, flag }, context, path);
    if (!opened.ok) return opened;
    const file = new VfsFile(opened.value.id, path, !reads, opened.value.staged === true);
    const stop = aborted(context, path);
    if (stop) {
      await file.close(false, context);
      return stop;
    }
    return ok(file);
  }

  async openBinaryReader(path: string, options: { noFollow?: boolean } | undefined, context: Context): Promise<Result<BinaryReader, FileError>> {
    const handle = await openHandle(this.resolve(path), options?.noFollow === true, this.call, context);
    return handle.ok ? ok(new VfsBinaryReader(handle.value)) : handle;
  }

  private async writeOnce(path: string, data: Uint8Array, append: boolean, context: Context): Promise<Result<void, FileError>> {
    return this.run("vfs_write", { path, data, append }, context, path);
  }

  /** With one `vfs_write`, or past `MAX_CALL_BYTES` in pieces: the file at `path` is then the old one until the end. */
  async writeFile(path: string, content: string | Uint8Array, context: Context): Promise<Result<void, FileError>> {
    const p = this.resolve(path);
    const data = whole(content);
    if (data) return this.writeOnce(p, data, false, context);
    const opened = await this.openAs(p, "replace", context);
    if (!opened.ok) return opened;
    const file = opened.value;
    let at = 0;
    for (const piece of piecesOf(content)) {
      const done = await file.write(at, piece, context);
      if (!done.ok) {
        await file.close(false, context);
        return done;
      }
      at += piece.length;
    }
    return file.close(true, context);
  }

  /** Each piece is written at once, so a failure leaves those before it, as Node's `appendFile` does. */
  async appendFile(path: string, content: string | Uint8Array, context: Context): Promise<Result<void, FileError>> {
    const p = this.resolve(path);
    const data = whole(content);
    if (data) return this.writeOnce(p, data, true, context);
    for (const piece of piecesOf(content)) {
      const done = await this.writeOnce(p, piece, true, context);
      if (!done.ok) return done;
    }
    return ok(undefined);
  }

  /** A host call whose value is `{}`, as `void`. */
  private async run(name: string, args: Record<string, unknown>, context: Context, path: string): Promise<Result<void, FileError>> {
    const done = await this.host<object>(name, args, context, path);
    return done.ok ? ok(undefined) : done;
  }

  async truncateFile(path: string, size: number, context: Context): Promise<Result<void, FileError>> {
    const p = this.resolve(path);
    if (!Number.isSafeInteger(size) || size < 0) {
      return err(new FileError("invalid", "File size must be a non-negative safe integer", p));
    }
    return this.run("vfs_truncate", { path: p, size }, context, p);
  }

  async flushFile(path: string, context: Context): Promise<Result<void, FileError>> {
    const p = this.resolve(path);
    return this.run("vfs_flush", { path: p }, context, p);
  }

  async flushDir(path: string, context: Context): Promise<Result<void, FileError>> {
    const p = this.resolve(path);
    return this.run("vfs_flush_dir", { path: p }, context, p);
  }

  async renameFile(sourcePath: string, destinationPath: string, context: Context): Promise<Result<void, FileError>> {
    const from = this.resolve(sourcePath);
    return this.run("vfs_rename", { from, to: this.resolve(destinationPath) }, context, from);
  }

  /**
   * The fs-tools built-in's `move`: `renameFile` that never replaces what is at the destination, stays inside one
   * top-level mount and creates the destination's missing parent folders (Rust `vfs_move`).
   */
  async moveFile(sourcePath: string, destinationPath: string, context: Context): Promise<Result<void, FileError>> {
    const from = this.resolve(sourcePath);
    return this.run("vfs_move", { from, to: this.resolve(destinationPath) }, context, from);
  }

  async fileInfo(path: string, context: Context): Promise<Result<FileInfo, FileError>> {
    const p = this.resolve(path);
    return this.host<FileInfo>("vfs_info", { path: p }, context, p);
  }

  async listDir(path: string, context: Context): Promise<Result<FileInfo[], FileError>> {
    const p = this.resolve(path);
    return this.host<FileInfo[]>("vfs_list", { path: p }, context, p);
  }

  /**
   * Durable's `listFiles`, plus PiDroid's `glob` (fs-search): only entries whose relative path matches it, matched in
   * Rust with `globset` (`vfs/glob.rs`), so an agent's glob never becomes a JS `RegExp`.
   */
  async listFiles(path: string, options: (ListFilesOptions & { glob?: string }) | undefined, context: Context): Promise<Result<PiDroidListing, FileError>> {
    const p = this.resolve(path);
    return this.host<PiDroidListing>("vfs_list_files", { ...options, path: p }, context, p);
  }

  /**
   * Searches one file in Rust (`vfs_grep_file`, the fs-search built-in's `grep`): the `regex` crate runs the
   * agent's pattern in linear time on whole lines, reading a file of any size line by line. Binary files are skipped,
   * as are `/shared` files over 32 MiB. An abort stops the search inside the file.
   */
  async grepFile(path: string, options: GrepFileOptions, context: Context): Promise<Result<GrepFileResult, FileError>> {
    const p = this.resolve(path);
    return this.host<GrepFileResult>("vfs_grep_file", { ...options, path: p }, context, p);
  }

  /** Which of `paths` (relative, `/`-separated) match `glob`, matched in Rust (`vfs_glob_match`, `vfs/glob.rs`). */
  async globMatch(glob: string, paths: string[], context: Context): Promise<Result<boolean[], FileError>> {
    const res = await this.host<{ matches: boolean[] }>("vfs_glob_match", { glob, paths }, context);
    return res.ok ? ok(res.value.matches) : res;
  }

  async openDirReader(path: string, context: Context): Promise<Result<DirReader, FileError>> {
    const info = await this.fileInfo(path, context);
    if (!info.ok) return info;
    if (info.value.kind !== "directory") {
      return err(new FileError("not_directory", `${info.value.path}: not a directory`, info.value.path));
    }
    return ok(new VfsDirReader(info.value.path, this.call));
  }

  /** A watcher (`vfs_watch`): coverage starts with Rust's first snapshot, taken before this resolves. */
  async watch(targets: readonly WatchTarget[], onChange: (change: FileChange) => void, context: Context): Promise<Result<FileWatcher, FileError>> {
    const resolved = targets.map(t => ({ path: this.resolve(t.path), recursive: t.recursive === true, exclude: t.exclude }));
    const started = await this.host<{ id: number; mode: "native" | "polling" }>("vfs_watch", { targets: resolved }, context);
    return started.ok ? ok(new VfsWatcher(started.value.id, started.value.mode, onChange)) : started;
  }

  async canonicalPath(path: string, context: Context): Promise<Result<string, FileError>> {
    const p = this.resolve(path);
    return this.host<string>("vfs_canonical", { path: p }, context, p);
  }

  async exists(path: string, context: Context): Promise<Result<boolean, FileError>> {
    const p = this.resolve(path);
    return this.host<boolean>("vfs_exists", { path: p }, context, p);
  }

  async createDir(path: string, options: { recursive?: boolean } | undefined, context: Context): Promise<Result<void, FileError>> {
    const p = this.resolve(path);
    return this.run("vfs_mkdir", { path: p, recursive: options?.recursive ?? true }, context, p);
  }

  async remove(path: string, options: { recursive?: boolean; force?: boolean } | undefined, context: Context): Promise<Result<void, FileError>> {
    const p = this.resolve(path);
    return this.run("vfs_remove", { path: p, recursive: options?.recursive ?? false, force: options?.force ?? false }, context, p);
  }

  private async temp(args: Record<string, unknown>, context: Context): Promise<Result<string, FileError>> {
    const made = await this.host<string>("vfs_temp", args, context);
    if (made.ok) this.temps.add(made.value);
    return made;
  }

  createTempDir(prefix: string | undefined, context: Context): Promise<Result<string, FileError>> {
    return this.temp({ kind: "dir", prefix }, context);
  }

  createTempFile(options: { prefix?: string; suffix?: string } | undefined, context: Context): Promise<Result<string, FileError>> {
    return this.temp({ kind: "file", prefix: options?.prefix, suffix: options?.suffix }, context);
  }

  async exec(
    _command: string | readonly string[],
    _options: ShellExecOptions | undefined,
    _context: Context,
  ): Promise<Result<ShellExecResult, ExecutionError>> {
    return err(new ExecutionError("shell_unavailable", "exec is not supported in PiDroid v1"));
  }

  /** Removes the temporary paths this environment created; runs even when `context` is aborted. */
  async cleanup(_context: Context): Promise<void> {
    const paths = [...this.temps];
    this.temps.clear();
    for (const path of paths) {
      await hostCall("vfs_remove", { path, recursive: true, force: true }).catch(() => {});
    }
  }
}

/** A conversation's working directory when its agent sets none. */
export const DEFAULT_CWD = "/workspace";

/**
 * `HarnessOptions.env`: an environment at the conversation's `cwd`, default `/workspace`, serving the tool call whose
 * gate bound `context` (`bindCall`), if any. Durable passes the same `Context` to `beforeTool` and to this.
 */
export function vfsEnv(target: { cwd?: string | null }, context: Context): VfsExecutionEnv {
  return new VfsExecutionEnv(target.cwd ?? DEFAULT_CWD, callOf(context));
}
