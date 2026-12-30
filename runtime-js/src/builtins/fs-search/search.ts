// Pure helpers of the `fs-search` built-in (plan 1d Task 7): the bounded output buffer and the closing notes. No host
// calls here, so `test/fs-search.test.mjs` runs them in Node. Patterns and globs are matched in Rust
// (`vfs_grep_file`, `vfs_list_files` `glob`, `vfs_glob_match`; core/pidroid-core/src/vfs/{grep,glob}.rs): the agent
// picks them, and the `regex` crate runs in linear time where QuickJS's backtracking `RegExp` could exceed the CPU
// budget (F15). No agent pattern reaches a JS `RegExp`.

/** pi-coding-agent 1.6.1 `truncate.js` `GREP_MAX_LINE_LENGTH`: each line is cut to this many characters. */
export const GREP_MAX_LINE_LENGTH = 500;
/** pi-coding-agent 1.6.1 `truncate.js` `DEFAULT_MAX_BYTES`: Durable's `outputLimits` applies it (README "Tools"). */
export const DEFAULT_MAX_BYTES = 50 * 1024;
/** pi-durable 1.6.1 `truncate.js` `DEFAULT_MAX_LINES`: Durable's default line cap for tool output. */
export const DEFAULT_MAX_LINES = 2000;
/** Room kept below both caps for the closing notes, so Durable's truncation never drops them. */
const NOTE_BYTES = 2048;
const NOTE_LINES = 10;
/** UTF-8 bytes the names a listing left out share in their note. */
const LEFT_OUT_NAME_BYTES = 512;
/** UTF-8 bytes the names of files not searched share: they are spent from the model's context. */
const NOT_SEARCHED_NAME_BYTES = 1024;
/** Binary files the note names: a tree may hold many, and the model seldom needs them. */
const NOTED_BINARY_FILES = 3;

/** The note that ends a result cut at its limit. */
export function limitLine(limit: number): string {
  return `[limit of ${limit} reached; narrow the search]`;
}

/** The note that ends a result whose lines went past the output budget. */
export const BYTES_LINE = `[limit of ${DEFAULT_MAX_BYTES / 1024}KB reached; narrow the search]`;

/** The note of a listing that did not reach every file (`grep`) or entry (`find`). */
export const LISTING_CUT = {
  grep: "[file listing cut short (very large tree): not every file was searched; search a subdirectory]",
  find: "[file listing cut short (very large tree): there may be more matches; search a subdirectory]",
};

/** Why a listing left a folder or file out (`listFiles`' `notSearched`). */
export const LEFT_OUT_REASONS = ["unreadable", "name"] as const;

/** The note of what a listing left out: `count` folders and files, `names` being the first of them. */
export function leftOutLine(count: number, names: readonly string[]): string {
  let room = LEFT_OUT_NAME_BYTES;
  const shown: string[] = [];
  for (const name of names) {
    room -= utf8Length(name) + 2;
    if (room < 0) break;
    shown.push(name);
  }
  const more = count - shown.length;
  const list =
    shown.length === 0
      ? `${count} ${count === 1 ? "file or folder" : "files or folders"}`
      : `${shown.join(", ")}${more > 0 ? ` and ${more} more` : ""}`;
  return `[left out, could not be read or not a UTF-8 name: ${list}]`;
}

/** Why `grep` left a file, or a line of it, unsearched; the order of their notes. */
export const NOT_SEARCHED_REASONS = ["binary", "large", "busy", "longLine"] as const;
export type NotSearchedReason = (typeof NOT_SEARCHED_REASONS)[number];

const NOTE_OF: Record<NotSearchedReason, string> = {
  binary: "binary",
  large: "over 32MB in a shared folder",
  busy: "no room beside other shared-folder reads (can be searched again)",
  longLine: "lines over 32MB",
};

/**
 * What `grep` did not search: every file counted, and as many named as `NOT_SEARCHED_NAME_BYTES` holds, the rarer
 * reasons before binary files.
 */
export class NotSearched {
  /** Files left out, or searched only in part. */
  count = 0;
  private readonly found: Record<NotSearchedReason, { count: number; bytes: number; files: { path: string; name: string }[] }> = {
    binary: { count: 0, bytes: 0, files: [] },
    large: { count: 0, bytes: 0, files: [] },
    busy: { count: 0, bytes: 0, files: [] },
    longLine: { count: 0, bytes: 0, files: [] },
  };

  /** Records `path`; `line` is its first line too long to search. */
  add(path: string, reason: NotSearchedReason, line?: number): void {
    const of = this.found[reason];
    this.count++;
    of.count++;
    const name = line === undefined ? path : `${path}:${line}`;
    const bytes = utf8Length(name) + 2;
    // Once one name is left out, the later ones are too: the note names the first files.
    if (of.files.length === of.count - 1 && of.bytes + bytes <= NOT_SEARCHED_NAME_BYTES) {
      of.files.push({ path, name });
      of.bytes += bytes;
    }
  }

  /** Whether matches may be missing for a reason other than a file being binary. */
  get textLeft(): boolean {
    return this.found.large.count + this.found.busy.count + this.found.longLine.count > 0;
  }

  /** One note per reason, and the files named. The note names at most `NOTED_BINARY_FILES` of the binary ones. */
  report(): { notes: string[]; files: { path: string; reason: NotSearchedReason }[] } {
    let room = NOT_SEARCHED_NAME_BYTES;
    const named: Partial<Record<NotSearchedReason, { path: string; name: string }[]>> = {};
    for (const reason of ["longLine", "busy", "large", "binary"] as const) {
      const files = (named[reason] = [] as { path: string; name: string }[]);
      for (const f of this.found[reason].files) {
        const bytes = utf8Length(f.name) + 2;
        if (bytes > room) break;
        room -= bytes;
        files.push(f);
      }
    }
    const notes: string[] = [];
    const files: { path: string; reason: NotSearchedReason }[] = [];
    for (const reason of NOT_SEARCHED_REASONS) {
      const { count } = this.found[reason];
      if (count === 0) continue;
      const all = named[reason]!;
      const names = reason === "binary" ? all.slice(0, NOTED_BINARY_FILES) : all;
      const more = count - names.length;
      const list =
        names.length === 0
          ? `${count} ${count === 1 ? "file" : "files"}`
          : `${names.map(f => f.name).join(", ")}${more > 0 ? ` and ${more} more` : ""}`;
      // A file is named with one of its long lines, though it may hold more.
      const which = reason === "longLine" && names.length > 0 ? " (the first in each file)" : "";
      notes.push(`[not searched, ${NOTE_OF[reason]}${which}: ${list}]`);
      files.push(...all.map(f => ({ path: f.path, reason })));
    }
    return { notes, files };
  }
}

/** UTF-8 bytes of `s`. */
export function utf8Length(s: string): number {
  let n = 0;
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    if (c < 0x80) n += 1;
    else if (c < 0x800) n += 2;
    else if (c >= 0xd800 && c <= 0xdbff && i + 1 < s.length) {
      n += 4;
      i++;
    } else n += 3;
  }
  return n;
}

/**
 * Output lines within the budget Durable keeps (`DEFAULT_MAX_BYTES`, `DEFAULT_MAX_LINES`), less room for the closing
 * notes. As upstream's `pushLine` (pi-coding-agent 1.6.1 `grep.js`: "keep counting but stop storing"), lines past the
 * budget are counted, not stored, so memory stays bounded however many lines a search produces.
 */
export class OutputBuffer {
  readonly lines: string[] = [];
  private bytes = 0;
  /** Lines were dropped past the budget. */
  cut = false;

  /** Stores `line` if it fits; returns whether it did. */
  push(line: string): boolean {
    if (this.cut) return false;
    const n = utf8Length(line) + 1;
    if (this.bytes + n > DEFAULT_MAX_BYTES - NOTE_BYTES || this.lines.length >= DEFAULT_MAX_LINES - NOTE_LINES) {
      this.cut = true;
      return false;
    }
    this.bytes += n;
    this.lines.push(line);
    return true;
  }

  /** Bytes still free for lines. */
  get room(): number {
    return Math.max(0, DEFAULT_MAX_BYTES - NOTE_BYTES - this.bytes);
  }

  /** The text, with `notes` after the lines (the byte note when lines were dropped). */
  text(notes: string[]): string {
    return [...this.lines, ...(this.cut ? [BYTES_LINE] : []), ...notes].join("\n");
  }
}
