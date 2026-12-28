// Reading a skill invocation's user message apart into the skill's block and the typed text (`invoke.ts` writes it).

/**
 * Splits a skill block off the start of a user message: upstream's `parseSkillBlock` regex (pi-coding-agent 1.8.0
 * `dist/core/agent-session.js` L63–73, which its interactive mode uses to show a skill invocation apart from the typed
 * text: `modes/interactive/interactive-mode.js` L3383) with two differences. The body is matched greedily, so a body
 * holding `\n</skill>\n\n` never shows as typed text (only the user's own text can then be cut); and what follows
 * the block may start after one newline, as an attachment's path line does when nothing was typed (`userContent`).
 */
const SKILL_BLOCK = /^<skill name="[^"]+" location="[^"]+">\n[\s\S]*\n<\/skill>(?:\n\n?([\s\S]+))?$/;

/** The text shown for a user message that starts with a skill block: what follows it, trimmed; `""` when none. */
export function afterSkillBlock(text: string): string {
  return SKILL_BLOCK.exec(text)?.[1]?.trim() ?? "";
}
