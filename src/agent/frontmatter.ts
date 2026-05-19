/**
 * Shared frontmatter parsing utilities.
 *
 * Used by OPFSResourceLoader (skills/prompts) and PiRpcServer (get_skill_content).
 * Only handles simple `key: value` pairs — no nesting, arrays, or quoted values.
 *
 * TODO: handle CRLF line endings; currently \r\n files fall through as no-frontmatter.
 * TODO(phase-5): Replace with a proper YAML parser once usage grows beyond simple pairs.
 */

const FRONTMATTER_RE = /^---\n([\s\S]*?)\n---\n?/;

/**
 * Parse YAML-like frontmatter from the start of a markdown string.
 * Returns the parsed key/value metadata and the body text after the block.
 * When no frontmatter block is present, meta is empty and body equals the full source.
 */
export function parseFrontmatter(source: string): { meta: Record<string, string>; body: string } {
  const m = source.match(FRONTMATTER_RE);
  if (!m) return { meta: {}, body: source };
  const meta: Record<string, string> = {};
  for (const line of m[1]!.split("\n")) {
    const idx = line.indexOf(":");
    if (idx === -1) continue;
    const k = line.slice(0, idx).trim();
    const v = line.slice(idx + 1).trim();
    if (k) meta[k] = v;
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
