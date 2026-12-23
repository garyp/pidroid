// The `a2ui` skill, generated at boot (`describeDerived().skills`, which Rust installs under
// `/resources/skills/a2ui/`).
// The A2UI instructions are read on demand, not put in the system prompt (owner, 2026-11-27): the `skills` section
// lists this skill, and the model reads its files when it wants to draw UI.
//
// The text is upstream's: `SkillGenerator(new ExpressFormat([catalog]))` from `@a2ui/agent` (`src/skill/generator.d.ts`)
// gives the `a2ui-core` skill (`generateCoreSkill`: the Express output contract, grammar rules and system functions,
// the overall guidance) and one catalog skill (`generateCatalogSkill`: the catalog reference). The SDK splits no
// finer, so the catalog skill is cut along its own `## ` sections into a components, a functions and a guidelines file,
// with nothing changed or dropped. Only `SKILL.md` (`skill-body.md`), which says how the pieces fit PiDroid's `render_ui`, and the chart example (`chart-example.md`) are ours, as plain Markdown.
import { ExpressFormat, SkillGenerator } from "@a2ui/agent";
import { pidroidCatalog } from "./catalog.ts";
import { chartsCatalog } from "./charts.ts";
import chartExample from "./chart-example.md";
import skillBody from "./skill-body.md";

export const SKILL_NAME = "a2ui";
export const SKILL_DESCRIPTION =
  "Show interactive UI (lists, forms, cards, summaries) in the conversation and on Home. Read before calling render_ui.";

/**
 * `SKILL.md`'s body, plain
 * Markdown in `skill-body.md`, imported as text. The last paragraph is upstream's `appInstructions` pattern for actions.
 */
const SKILL_BODY: string = skillBody;

/**
 * The one worked example of `charts.md`: a sine wave whose amplitude and frequency follow two sliders, with a readout
 * (`chart-example.md`, imported as text). `test/a2ui.test.mjs` compiles it, so it cannot drift from the catalogs.
 */
export const CHART_EXAMPLE: string = chartExample;

/**
 * The catalog skill's sections, in this order: the properties components share (absent when a catalog has none) and the
 * component signatures in components.md, the function signatures in functions.md, every other section in guidelines.md.
 */
const COMMON = "## Common Component Properties";
const COMPONENTS = "## Positional Component Signatures";
const FUNCTIONS = "## Positional Function Signatures";

/** With several catalogs upstream heads each catalog skill with `# Catalog: <id>`; the files here start at the sections. */
function dropTitle(md: string): string {
  return md.replace(/^# Catalog: .*\n+/, "");
}

/** Upstream's generated skill contents (frontmatter dropped): the core skill and the PiDroid catalog's skill. */
export function generatedSkills(): { core: string; catalog: string; charts: string } {
  const basic = pidroidCatalog().transformedCatalog;
  const charts = chartsCatalog().transformedCatalog;
  const generator = new SkillGenerator(new ExpressFormat([basic, charts]));
  return {
    core: generator.generateCoreSkill().content,
    // Explicitly without examples, so a later catalog that carries some cannot slip them back in.
    catalog: dropTitle(generator.generateCatalogSkill({ catalog: basic, includeExamples: false }).content),
    charts: dropTitle(generator.generateCatalogSkill({ catalog: charts, includeExamples: false }).content),
  };
}

/** `md` cut before each line starting `## `; throws if text comes before the first heading. */
function sections(md: string): string[] {
  const text = md.trimStart();
  if (!text.startsWith("## ")) throw new Error("a2ui skill: the catalog skill does not start with a ## section");
  return text.split(/^(?=## )/m);
}

/** The skill's files, by name relative to `skills/a2ui/`. */
export function skillFiles(): Record<string, string> {
  const { core, catalog, charts } = generatedSkills();
  const parts = sections(catalog);
  const take = (heading: string): string => {
    const found = parts.filter(p => p.startsWith(`${heading}\n`));
    if (found.length !== 1) throw new Error(`a2ui skill: expected one "${heading}" section, found ${found.length}`);
    return found[0];
  };
  const components = take(COMPONENTS);
  const functions = take(FUNCTIONS);
  const common = parts[0].startsWith(`${COMMON}\n`) ? 1 : 0;
  if (parts[common] !== components || parts[common + 1] !== functions) {
    throw new Error("a2ui skill: the catalog skill's sections are not in the expected order");
  }
  return {
    "SKILL.md": `---\nname: ${SKILL_NAME}\ndescription: ${SKILL_DESCRIPTION}\n---\n\n${SKILL_BODY}`,
    "core.md": core,
    "components.md": parts.slice(0, common + 1).join(""),
    "functions.md": functions,
    "guidelines.md": parts.slice(common + 2).join(""),
    "charts.md": `# Charts\n\n${charts.trimEnd()}\n\n${CHART_EXAMPLE}`,
  };
}
