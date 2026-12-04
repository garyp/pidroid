// Explicit invocation from the composer (plan 2d Task 4, owner answer 6): the user picks a skill that is on, and the
// turn's user message is upstream's `/skill:` block followed by the typed text.
//
// Upstream: pi-coding-agent 1.8.0 (latest, `npm view`, 2026-12-04) `AgentSession._expandSkillCommand`
// (`dist/core/agent-session.js` L1850–1874): the body is `stripFrontmatter(content).trim()` (`parseFrontmatter(…).body`,
// `dist/utils/frontmatter.js` L26), the block is
// `<skill name="N" location="L">\nReferences are relative to D.\n\n<body>\n</skill>`, and the trimmed arguments follow
// after a blank line when there are any. `test/skills-invoke.test.mjs` `block_matches_upstream` compares this with
// upstream's own output (`scripts/skills-parity.mjs`). Upstream's `parseSkillBlock` (L63–73) splits it again for
// display, which `ui-feed.ts` mirrors.
//
// Differences from upstream: the skill is chosen in the composer, not typed as `/skill:<name>` (owner answer 6); an
// unknown skill, or one that is not on, refuses the turn (`NotFound: …`) instead of sending the text as typed; the
// text read is Rust's (`skillInvocation`), at most `MAX_INVOKE_BYTES`.
import type { Context } from "@earendil-works/chord/context";
import { parseFrontmatter, type Skill } from "./format.ts";
import { skillInvocation } from "./index.ts";

/** Most bytes of `SKILL.md` the composer can use (plan 2d Caps); a larger skill is read by the agent instead. */
export const MAX_INVOKE_BYTES = 128 * 1024;

/**
 * Upstream's skill block for `skill`, whose `SKILL.md` text is `raw`, followed by `text` (trimmed) after a blank line
 * when there is any (`_expandSkillCommand` L1860–1863).
 */
export function skillBlock(skill: Skill, raw: string, text: string): string {
  const body = parseFrontmatter(raw).body.trim();
  const block = `<skill name="${skill.name}" location="${skill.filePath}">\nReferences are relative to ${skill.baseDir}.\n\n${body}\n</skill>`;
  const args = text.trim();
  return args ? `${block}\n\n${args}` : block;
}

/**
 * The user message text for invoking skill `name` with typed `text`: `skillBlock` over the text `skillInvocation`
 * returns (for a user skill, the `SKILL.md` bytes Rust hashed and reports on, never a read of the built-in's own).
 * Throws `NotFound: no skill named <name> is on` and `LimitExceeded: …` (over `MAX_INVOKE_BYTES`).
 */
export async function invocationContent(name: string, text: string, context: Context): Promise<string> {
  const { skill, raw } = await skillInvocation(name, context);
  const bytes = new TextEncoder().encode(raw).length;
  if (bytes > MAX_INVOKE_BYTES) {
    throw new Error(
      `LimitExceeded: skill ${skill.name} is ${bytes} bytes; at most ${MAX_INVOKE_BYTES} can be used from the composer. Ask the agent to read it instead.`,
    );
  }
  return skillBlock(skill, raw, text);
}
