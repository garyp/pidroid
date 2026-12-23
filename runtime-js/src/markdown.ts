// Writing untrusted text into Markdown.

/** The longest run of `ch` in `s`. */
export function longestRun(s: string, ch: string): number {
  let best = 0;
  let run = 0;
  for (const c of s) {
    run = c === ch ? run + 1 : 0;
    if (run > best) best = run;
  }
  return best;
}

/**
 * `text` as a CommonMark code span (§6.1): a backtick run one longer than the longest in `text`, padded with a space on
 * each side when `text` starts or ends with a backtick, or starts and ends with a space (which the parser would strip).
 * Empty `text` gives a span holding one space.
 */
export function codeSpan(text: string): string {
  // An empty span would be read as a literal pair of backticks; a lone space is a valid span (§6.1: not stripped).
  if (text === "") return "` `";
  const ticks = "`".repeat(longestRun(text, "`") + 1);
  const pad =
    text.startsWith("`") || text.endsWith("`") || (text.length > 1 && text.startsWith(" ") && text.endsWith(" ") && text.trim() !== "");
  return pad ? `${ticks} ${text} ${ticks}` : `${ticks}${text}${ticks}`;
}
