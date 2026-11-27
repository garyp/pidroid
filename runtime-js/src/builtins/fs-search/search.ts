// Pure helpers of the `fs-search` built-in (plan 1d Task 7): globs with upstream's semantics and the bounded output
// buffer. No host calls here, so `test/fs-search.test.mjs` runs them in Node. Line matching is in Rust
// (`vfs_grep_file`, core/pidroid-core/src/vfs/grep.rs): the agent picks the pattern, and the `regex` crate runs in
// linear time where QuickJS's backtracking `RegExp` could exceed the CPU budget (F15).
import picomatch from "picomatch/posix.js";

/** pi-coding-agent 1.6.1 `truncate.js` `GREP_MAX_LINE_LENGTH`: each line is cut to this many characters. */
export const GREP_MAX_LINE_LENGTH = 500;
/** pi-coding-agent 1.6.1 `truncate.js` `DEFAULT_MAX_BYTES`: Durable's `outputLimits` applies it (README "Tools"). */
export const DEFAULT_MAX_BYTES = 50 * 1024;
/** pi-durable 1.6.1 `truncate.js` `DEFAULT_MAX_LINES`: Durable's default line cap for tool output. */
export const DEFAULT_MAX_LINES = 2000;
/** Room kept below both caps for the closing notes, so Durable's truncation never drops them. */
const NOTE_BYTES = 256;
const NOTE_LINES = 2;

/**
 * A matcher for `glob` against paths relative to the search path. As pi-coding-agent's descriptions say, a glob
 * without "/" (e.g. "*.ts") matches file names at any depth (picomatch `matchBase`); a leading "./" is dropped and
 * dotfiles match, as upstream's `rg --hidden` / `fd --hidden` calls do.
 */
export function globMatcher(glob: string): (relPath: string) => boolean {
  const g = glob.replace(/^(?:\.\/)+/, "");
  return picomatch(g, { dot: true, matchBase: !g.includes("/") });
}

/** The note that ends a result cut at its limit. */
export function limitLine(limit: number): string {
  return `[limit of ${limit} reached; narrow the search]`;
}

/** The note that ends a result whose lines went past the output budget. */
export const BYTES_LINE = `[limit of ${DEFAULT_MAX_BYTES / 1024}KB reached; narrow the search]`;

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

  push(line: string): void {
    if (this.cut) return;
    const n = utf8Length(line) + 1;
    if (this.bytes + n > DEFAULT_MAX_BYTES - NOTE_BYTES || this.lines.length >= DEFAULT_MAX_LINES - NOTE_LINES) {
      this.cut = true;
      return;
    }
    this.bytes += n;
    this.lines.push(line);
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
