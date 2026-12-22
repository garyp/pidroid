// The `docs` extension: the `docs` system-prompt section, pointing the model at the read-only `/resources` mount
// (plan 1d Task 4). It follows pi-coding-agent 1.6.1's `promptSections.docs` (`dist/core/system-prompt.js`), adapted
// to PiDroid's paths. The model reads the files with the ordinary `read` tool (`read /fs/resources` is allowed by
// default). The `skills` section moved to the `skills` built-in (plan 2d Task 3).
import { defineExtension, section } from "@earendil-works/pi-durable";

/** The `docs` section's text (tagged: rendered as `<docs>…</docs>`). */
export const DOCS_SECTION = [
  "PiDroid documentation (read only when the user asks about the harness itself, its extensions, skills, codemode or how PiDroid works):",
  "- Main documentation: /resources/README.md",
  "- Additional docs: /resources/docs",
  "- Examples: /resources/examples (extensions)",
  "- Package sources: /resources/src (Pi Durable, pi-ai, pi-schema, chord, pi-codemode: README, .d.ts types and compiled .js)",
  "- When reading PiDroid docs or examples, resolve docs/... under Additional docs and examples/... under Examples, not the current working directory",
  "- When asked about: how PiDroid works (docs/how-pi-works.md), extensions (docs/extensions.md, docs/extension-ui.md for commands and UI slots, examples/durable/, examples/extensions/), skills (docs/skills.md), codemode scripts (docs/codemode.md)",
  "- Before implementing harness changes, read the relevant docs and examples in full, following related cross-references.",
].join("\n");

export const Docs = defineExtension({
  name: "docs",
  sections: [section("docs", () => DOCS_SECTION)],
});
