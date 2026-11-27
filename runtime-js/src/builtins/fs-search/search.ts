// Pure helpers of the `fs-search` built-in (plan 1d Task 7): line matching with pi-coding-agent's line cut, pattern
// compilation, and globs with upstream's semantics. No host calls here, so `test/fs-search.test.mjs` runs them in Node.
import picomatch from "picomatch/posix.js";

/** pi-coding-agent 1.6.1 `truncate.js` `GREP_MAX_LINE_LENGTH`: each line is cut to this many characters. */
export const GREP_MAX_LINE_LENGTH = 500;
/** pi-coding-agent 1.6.1 `truncate.js` `DEFAULT_MAX_BYTES`: Durable's `outputLimits` applies it (README "Tools"). */
export const DEFAULT_MAX_BYTES = 50 * 1024;

/** One output line: a match, or a context line around one. `line` is 1-based; `cut` says the text was cut. */
export type GrepLine = { line: number; text: string; match: boolean; cut: boolean };

/**
 * At most `max` UTF-16 code units of `text`, without splitting a surrogate pair (pi-coding-agent 1.6.1 `truncate.js`
 * `sliceHead`).
 */
export function cutLine(text: string, max = GREP_MAX_LINE_LENGTH): string {
  if (text.length <= max) return text;
  const hi = text.charCodeAt(max - 1);
  const lo = text.charCodeAt(max);
  const split = hi >= 0xd800 && hi <= 0xdbff && lo >= 0xdc00 && lo <= 0xdfff;
  return text.slice(0, split ? max - 1 : max);
}

/**
 * The lines of `text` that `re` matches, with `context` lines before and after each, in order and each once. Every
 * line is cut to `GREP_MAX_LINE_LENGTH` characters before `re` runs on it (F15), and the cut text is what is returned.
 * Only the line terminator is stripped (`\n`, `\r\n`), as upstream's grep does. `re` must not be global or sticky.
 */
export function grepText(text: string, re: RegExp, context: number): GrepLine[] {
  const lines = text.split("\n");
  if (lines.length > 0 && lines[lines.length - 1] === "") lines.pop();
  const full = (i: number) => (lines[i].endsWith("\r") ? lines[i].slice(0, -1) : lines[i]);
  const cut = (i: number) => cutLine(full(i));
  const matched: number[] = [];
  for (let i = 0; i < lines.length; i++) if (re.test(cut(i))) matched.push(i);
  const isMatch = new Set(matched);
  const out: GrepLine[] = [];
  /** The next line not yet emitted (0-based): overlapping windows emit each line once. */
  let next = 0;
  for (const i of matched) {
    const end = Math.min(lines.length, i + context + 1);
    for (let j = Math.max(next, i - context); j < end; j++) {
      const text = cut(j);
      out.push({ line: j + 1, text, match: isMatch.has(j), cut: text.length < full(j).length });
    }
    next = Math.max(next, end);
  }
  return out;
}

/** The regex for `pattern`: escaped when `literal`, case-insensitive when `ignoreCase`. */
export function compilePattern(pattern: string, opts: { ignoreCase?: boolean; literal?: boolean }): RegExp {
  const source = opts.literal ? pattern.replace(/[.*+?^${}()|[\]\\/]/g, "\\$&") : pattern;
  try {
    return new RegExp(source, opts.ignoreCase ? "i" : "");
  } catch (e) {
    throw new Error(`Invalid regex: ${e instanceof Error ? e.message : String(e)}`);
  }
}

/**
 * A matcher for `glob` against paths relative to the search path. As pi-coding-agent's descriptions say, a glob
 * without "/" (e.g. "*.ts") matches file names at any depth (picomatch `matchBase`); a leading "./" is dropped and
 * dotfiles match, as upstream's `rg --hidden` / `fd --hidden` calls do.
 */
export function globMatcher(glob: string): (relPath: string) => boolean {
  const g = glob.replace(/^(?:\.\/)+/, "");
  return picomatch(g, { dot: true, matchBase: !g.includes("/") });
}

/** Whether `bytes` looks binary: a NUL in its first 8 KiB (as git and ripgrep decide). */
export function isBinary(bytes: Uint8Array): boolean {
  const n = Math.min(bytes.length, 8 * 1024);
  for (let i = 0; i < n; i++) if (bytes[i] === 0) return true;
  return false;
}

/** The last line of a result cut at its limit. */
export function limitLine(limit: number): string {
  return `[limit of ${limit} reached; narrow the search]`;
}
