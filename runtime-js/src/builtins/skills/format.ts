// The Agent Skills file format as pi-coding-agent 1.8.0 reads it (plan 2d Task 1): frontmatter, name and description
// validation, and turning one SKILL.md's text into a skill. Ported from `dist/core/skills.js` and
// `dist/utils/frontmatter.js` of @earendil-works/pi-coding-agent 1.8.0 (packed; `scripts/skills-parity.mjs` records
// its output and `test/skills.test.mjs` compares this port with it). Upstream reads files with Node `fs`, which QuickJS
// does not have, so the read lives in `discover.ts` over `ExecutionEnv` and `skillFromText` here takes the text.
//
// Differences from upstream: `Skill` has no `sourceInfo` (Pi's package bookkeeping) but carries `source`, `extension`
// and `dir` (PiDroid's keys); `copyString` (a V8 slice-retention fix, #12649) is not ported, QuickJS has no such slices.
import { parse } from "yaml";

/** Max name length per spec (`skills.js` L8–9). */
export const MAX_NAME_LENGTH = 64;
/** Max description length per spec (`skills.js` L10–11). Longer descriptions load with a warning, as upstream. */
export const MAX_DESCRIPTION_LENGTH = 1024;

export type Skill = {
  name: string;
  description: string;
  /** The SKILL.md path as the environment spells it. */
  filePath: string;
  /** The skill's directory (`dirname(filePath)`). */
  baseDir: string;
  /** `disable-model-invocation: true` in the frontmatter (`skills.js` L262). */
  disableModelInvocation: boolean;
  source: "builtin" | "user" | "extension";
  /** The extension's name, when `source` is `"extension"`. */
  extension?: string;
  /**
   * `baseDir` relative to the discovery root, `/`-separated (`name` for `<root>/name/SKILL.md`). A user skill is one
   * level deep, so this is its directory name, the key of its review record (plan 2d F5). Without a root, the last
   * segment of `baseDir`.
   */
  dir: string;
};

export type SkillDiagnostic = { type: "warning" | "collision"; message: string; path: string };

// `frontmatter.js` L1–17 (`normalizeNewlines`, `extractFrontmatter`) with `text.js` `stripBom`. Copied as is.
const normalizeNewlines = (value: string): string => value.replace(/\r\n/g, "\n").replace(/\r/g, "\n");
const stripBom = (content: string): string => (content.startsWith("﻿") ? content.slice(1) : content);

function extractFrontmatter(content: string): { yamlString: string | null; body: string } {
  const normalized = normalizeNewlines(stripBom(content));
  if (!normalized.startsWith("---")) {
    return { yamlString: null, body: normalized };
  }
  const endIndex = normalized.indexOf("\n---", 3);
  if (endIndex === -1) {
    return { yamlString: null, body: normalized };
  }
  return {
    yamlString: normalized.slice(4, endIndex),
    body: normalized.slice(endIndex + 4).trim(),
  };
}

/**
 * Splits a leading `---` YAML block from the body (`frontmatter.js` L18–25). Throws the YAML parser's error on a
 * malformed block; YAML `null` or an empty block gives `{}`.
 */
export function parseFrontmatter(content: string): { frontmatter: Record<string, unknown>; body: string } {
  const { yamlString, body } = extractFrontmatter(content);
  if (!yamlString) {
    return { frontmatter: {}, body };
  }
  const parsed = parse(yamlString);
  return { frontmatter: (parsed ?? {}) as Record<string, unknown>, body };
}

/** Validates a skill name per the Agent Skills spec; the messages are `skills.js` L61–76's. Empty when valid. */
export function validateName(name: string): string[] {
  const errors: string[] = [];
  if (name.length > MAX_NAME_LENGTH) {
    errors.push(`name exceeds ${MAX_NAME_LENGTH} characters (${name.length})`);
  }
  if (!/^[a-z0-9-]+$/.test(name)) {
    errors.push(`name contains invalid characters (must be lowercase a-z, 0-9, hyphens only)`);
  }
  if (name.startsWith("-") || name.endsWith("-")) {
    errors.push(`name must not start or end with a hyphen`);
  }
  if (name.includes("--")) {
    errors.push(`name must not contain consecutive hyphens`);
  }
  return errors;
}

/** Validates a description per the Agent Skills spec; the messages are `skills.js` L80–89's. Empty when valid. */
export function validateDescription(description: unknown): string[] {
  const errors: string[] = [];
  if (typeof description !== "string" || description.trim() === "") {
    errors.push("description is required");
  } else if (description.length > MAX_DESCRIPTION_LENGTH) {
    errors.push(`description exceeds ${MAX_DESCRIPTION_LENGTH} characters (${description.length})`);
  }
  return errors;
}

const basename = (p: string): string => p.slice(p.lastIndexOf("/") + 1);
const dirname = (p: string): string => {
  const i = p.lastIndexOf("/");
  return i < 0 ? "." : i === 0 ? "/" : p.slice(0, i);
};

/**
 * One SKILL.md's text as a skill, and the diagnostics it earns (`skills.js` L208–266 `loadSkillFromFile`, minus the
 * read: `discover.ts` reads and reports a failed read as upstream L214–219 does). A malformed YAML block drops the
 * skill with a warning when the file is named `SKILL.md`; a missing or blank description drops it after warning;
 * name problems warn and keep it. `extension` and `dir` fill the skill's PiDroid fields (see `Skill`).
 */
export function skillFromText(
  filePath: string,
  raw: string,
  source: Skill["source"],
  extension?: string,
  dir?: string,
): { skill: Skill | null; diagnostics: SkillDiagnostic[] } {
  const diagnostics: SkillDiagnostic[] = [];
  const isDeclaredSkill = basename(filePath) === "SKILL.md";

  let frontmatter: Record<string, unknown>;
  try {
    ({ frontmatter } = parseFrontmatter(raw));
  } catch (error) {
    if (isDeclaredSkill) {
      const message = error instanceof Error ? error.message : "failed to parse skill file";
      diagnostics.push({ type: "warning", message, path: filePath });
    }
    return { skill: null, diagnostics };
  }

  const description = frontmatter.description;
  const hasDescription = typeof description === "string" && description.trim() !== "";
  if (!isDeclaredSkill && !hasDescription) {
    return { skill: null, diagnostics };
  }

  const skillDir = dirname(filePath);
  const parentDirName = basename(skillDir);

  for (const error of validateDescription(description)) {
    diagnostics.push({ type: "warning", message: error, path: filePath });
  }

  // The name from the frontmatter, or the parent directory's.
  const frontmatterName = typeof frontmatter.name === "string" ? frontmatter.name : undefined;
  const name = frontmatterName || parentDirName;
  for (const error of validateName(name)) {
    diagnostics.push({ type: "warning", message: error, path: filePath });
  }

  // Still loaded with warnings, unless the description is missing or blank.
  if (!hasDescription) {
    return { skill: null, diagnostics };
  }
  return {
    skill: {
      name,
      description,
      filePath,
      baseDir: skillDir,
      disableModelInvocation: frontmatter["disable-model-invocation"] === true,
      source,
      ...(extension === undefined ? {} : { extension }),
      dir: dir ?? parentDirName,
    },
    diagnostics,
  };
}
