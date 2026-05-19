/**
 * Shared frontmatter parsing utilities.
 *
 * Used by OPFSResourceLoader (skills/prompts) and PiRpcServer (get_skill_content).
 * Handles simple `key: value` pairs, block scalars (`key: |`), and folded scalars
 * (`key: >`). No nesting, inline arrays, or anchors.
 *
 * TODO(phase-5): Replace with a proper YAML parser once usage grows beyond block
 * scalar support (e.g., nested mappings, sequence lists, anchors).
 */

// Supports both LF and CRLF line endings.
const FRONTMATTER_RE = /^---\r?\n([\s\S]*?)\r?\n---\r?\n?/;

/**
 * Parse YAML-like frontmatter from the start of a markdown string.
 * Returns the parsed key/value metadata and the body text after the block.
 * When no frontmatter block is present, meta is empty and body equals the full source.
 *
 * Supports:
 *   - Simple `key: value` pairs (including empty values)
 *   - Block scalars (`key: |`) — preserves newlines, trims trailing newline
 *   - Folded scalars (`key: >`) — folds newlines to spaces, trims trailing whitespace
 */
export function parseFrontmatter(source: string): { meta: Record<string, string>; body: string } {
  const m = source.match(FRONTMATTER_RE);
  if (!m) return { meta: {}, body: source };
  const meta: Record<string, string> = {};
  // Normalize CRLF in the frontmatter body before splitting.
  const block = m[1]!.replace(/\r\n/g, "\n");
  const lines = block.split("\n");
  let i = 0;
  while (i < lines.length) {
    const line = lines[i]!;
    i++;
    const idx = line.indexOf(":");
    if (idx === -1) continue;
    const k = line.slice(0, idx).trim();
    if (!k) continue;
    const rawVal = line.slice(idx + 1);
    const indicator = rawVal.trim();

    if (indicator === "|" || indicator === ">") {
      // Collect indented continuation lines.
      const collected: string[] = [];
      while (i < lines.length) {
        const next = lines[i]!;
        // Continuation lines are indented (start with whitespace) or are blank.
        if (next === "" || next[0] === " " || next[0] === "\t") {
          collected.push(next.trimStart());
          i++;
        } else {
          break;
        }
      }
      if (indicator === "|") {
        // Literal block: preserve newlines, trim trailing newline.
        meta[k] = collected.join("\n").replace(/\n$/, "");
      } else {
        // Folded block: fold internal newlines to spaces, trim trailing whitespace.
        meta[k] = collected.join(" ").trimEnd();
      }
    } else {
      meta[k] = rawVal.trim();
    }
  }
  return { meta, body: source.slice(m[0]!.length) };
}

/**
 * Strip the YAML frontmatter block from the start of a markdown string and
 * trim any leading whitespace from the remaining body.
 * When no frontmatter block is present the source is returned unchanged.
 */
export function stripFrontmatter(source: string): string {
  return source.replace(FRONTMATTER_RE, "").trimStart();
}
