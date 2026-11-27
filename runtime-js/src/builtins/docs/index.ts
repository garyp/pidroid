// The `docs` extension: the `docs` and `skills` system-prompt sections, pointing the model at the read-only
// `/resources` mount (plan 1d Task 4). Both follow pi-coding-agent 1.6.1: `docs` is its `promptSections.docs`
// (`dist/core/system-prompt.js`) adapted to PiDroid's paths, and `skills` is its `formatSkillsForPrompt`
// (`dist/core/skills.js` L278–303) for a `read` tool, with the same XML escaping. The model reads the files with the
// ordinary `read` tool (`fs:/resources:read` is allowed by default). The skills are generated at build time;
// `dist/skills.json` lists them.
import { defineExtension, section } from "@earendil-works/pi-durable";
import skillsJson from "../../../dist/skills.json";

export type SkillEntry = { name: string; description: string; location: string };

/** The `docs` section's text (tagged: rendered as `<docs>…</docs>`). */
export const DOCS_SECTION = [
  "PiDroid documentation (read only when the user asks about the harness itself, its extensions, skills, codemode or how PiDroid works):",
  "- Main documentation: /resources/README.md",
  "- Additional docs: /resources/docs",
  "- Examples: /resources/examples (extensions)",
  "- Package sources: /resources/src (Pi Durable, pi-ai, pi-schema, chord, pi-codemode: README, .d.ts types and compiled .js)",
  "- When reading PiDroid docs or examples, resolve docs/... under Additional docs and examples/... under Examples, not the current working directory",
  "- When asked about: how PiDroid works (docs/how-pi-works.md), extensions (docs/extensions.md, examples/durable/, examples/extensions/), skills (docs/skills.md), codemode scripts (docs/codemode.md)",
  "- Before implementing harness changes, read the relevant docs and examples in full, following related cross-references.",
].join("\n");

/** pi-coding-agent's `escapeXml` (`dist/core/skills.js`): `& < > " '`. */
function escapeXml(s: string): string {
  return s
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&apos;");
}

/** The `skills` section's text for `skills`, or `undefined` (no section) when there are none. */
export function skillsSection(skills: readonly SkillEntry[]): string | undefined {
  if (skills.length === 0) return undefined;
  const lines = [
    "The following skills provide specialized instructions for specific tasks.",
    "Use the read tool to load a skill's file when the task matches its description.",
    "Resolve relative paths against the skill's directory (parent of SKILL.md). Use absolute paths in tool calls.",
    "",
    "<available_skills>",
  ];
  for (const skill of skills) {
    lines.push("  <skill>");
    lines.push(`    <name>${escapeXml(skill.name)}</name>`);
    lines.push(`    <description>${escapeXml(skill.description)}</description>`);
    lines.push(`    <location>${escapeXml(skill.location)}</location>`);
    lines.push("  </skill>");
  }
  lines.push("</available_skills>");
  return lines.join("\n");
}

const SKILLS: readonly SkillEntry[] = skillsJson as SkillEntry[];
const SKILLS_TEXT = skillsSection(SKILLS);

export const Docs = defineExtension({
  name: "docs",
  sections: [section("docs", () => DOCS_SECTION), section("skills", () => SKILLS_TEXT)],
});
