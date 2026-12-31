// The agent-facing extensions doc matches the loader (plan 2a Task 10).
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";

const doc = fs.readFileSync("agent-docs/docs/extensions.md", "utf8");
// The import map the build derives (`describeDerived().importMap`): the same one Rust serves.
const { describeDerived } = await (async () => {
  const { bundleNode } = await import("../build-plugin.mjs");
  const os = await import("node:os");
  const path = await import("node:path");
  const { pathToFileURL } = await import("node:url");
  const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-docs-")), "derived.mjs");
  await bundleNode({ contents: 'export { describeDerived } from "./src/derived.ts";\n', out, agent: true });
  return import(pathToFileURL(out).href);
})();
const map = describeDerived().importMap;

/** The "Available Imports" section, up to the next heading of its level. */
function section(title) {
  const start = doc.indexOf(`\n## ${title}\n`);
  assert.ok(start >= 0, title);
  const end = doc.indexOf("\n## ", start + 1);
  return doc.slice(start, end < 0 ? undefined : end);
}

test("extensions_doc_matches_the_loader", () => {
  const imports = section("Available Imports");
  const specs = [...Object.keys(map.virtual), ...Object.keys(map.pidroid).map(m => `pidroid:${m}`)];
  assert.ok(specs.length > 5);
  for (const spec of specs) assert.ok(imports.includes(`| \`${spec}\` |`), `${spec} is not in the Available Imports table`);
  // Plan 2c Task 5 (owner answer 8): a request names its call by the call's signal; a request without it gets no card.
  assert.ok(doc.includes("fetch(url, { signal: context.abortSignal })"));
  assert.ok(doc.includes("A request without the signal is not part of any call and fails with CapabilityRequired."));
  assert.ok(!doc.includes("pidroidContext"));
  // The Error Handling section gives the same remedy, and nested calls ask like any call (no "instead of parking").
  const errors = section("Error Handling");
  assert.ok(errors.includes("pass `context.abortSignal` to `fetch`"), "CapabilityRequired names the signal");
  assert.ok(errors.includes("gets no card, is refused, and leaves a notice in the Inbox"));
  assert.ok(!doc.includes("instead of parking"));
  // Plan 2c Task 7 (owner answer 2): waiting on a card counts as idle, and PiDroid may stop meanwhile.
  assert.ok(doc.includes("PiDroid counts the run as idle and may stop in the background until the user answers."));
  assert.ok(!/provisional/i.test(doc));
});

// The "Declaring a model provider" section names exactly the manifest fields Rust's parser accepts, and the example
// manifest it shows is made of them.
test("extensions_doc_declares_model_providers", () => {
  const rust = fs.readFileSync("../core/pidroid-core/src/ext/providers.rs", "utf8");
  const allowed = [...rust.matchAll(/&\[("[A-Za-z]+"(?:,\s*"[A-Za-z]+")*)\]/g)].map(x => x[1].match(/[A-Za-z]+/g));
  const top = allowed.find(f => f.includes("keyHint"));
  const origin = allowed.find(f => f.includes("pathPrefix"));
  assert.ok(top && origin, "the parser's field lists");
  const text = section("Declaring a model provider");
  for (const field of [...top, ...origin]) assert.ok(text.includes(`\`${field}`) || text.includes(`"${field}"`), field);
  const json = JSON.parse(/```json\n([\s\S]*?)\n```/.exec(text)[1]);
  const [decl] = Object.values(json.pidroid.providers);
  for (const k of Object.keys(decl)) assert.ok(top.includes(k), k);
  for (const o of decl.origins) for (const k of Object.keys(o)) assert.ok(origin.includes(k), k);
  assert.ok(Object.keys(json.pidroid.providers)[0].startsWith("ext-"));
  for (const spec of ["@earendil-works/pi-ai/models", "@earendil-works/pi-ai/api/openai-completions.lazy", "pidroid:model"]) {
    assert.ok(text.includes(spec), spec);
  }
});

// Plan 2c Task 10: the codemode page describes PiDroid's codemode, not upstream's pi process. It keeps upstream's
// Models section (Task 5m: `models: true`) and says what PiDroid changes: the card, the limits, UTC.
test("codemode_doc_matches_pidroid", () => {
  const page = fs.readFileSync("agent-docs/docs/codemode.md", "utf8");
  assert.equal(
    page.split("\n")[0],
    "> Adapted from the pi-coding-agent 1.12.0 documentation by Mario Zechner (MIT; see /resources/LICENSE-pi-coding-agent.md).",
  );
  assert.ok(!page.includes("Phase 2"), "no Phase 2 note");
  assert.ok(!page.includes("codemode.mode"), "no codemode.mode paragraph");
  assert.ok(page.includes("\n## Models\n"), "upstream's Models section stays");
  assert.ok(
    page.includes(
      "A call that needs the user's approval waits for it: the approval card appears in the chat under the codemode " +
        "call, and the script's await resolves once the user answers. A denied call rejects with an Error whose " +
        "message starts with CapabilityDenied. While a script waits for the user, PiDroid may stop in the background; " +
        "the script resumes where it was once the user answers.",
    ),
    "the Copy paragraph",
  );
  const limits = page.slice(page.indexOf("\n## Limits\n"));
  assert.ok(limits.includes("- A script's VM has 64 MiB of memory."));
  assert.ok(!page.includes("256 MB"));
  assert.ok(
    limits.includes(
      "- At most two codemode scripts run at once. At capacity, a new script waits for a free one in arrival order; " +
        "one that gets none within 60 seconds fails without running.",
    ),
  );
  // The compute limit the doc names is the core's.
  const wire = fs.readFileSync("../core/codemode/src/wire.rs", "utf8");
  const computeMs = Number(/pub const CODEMODE_COMPUTE_MS: u64 = ([\d_]+);/.exec(wire)[1].replaceAll("_", ""));
  assert.ok(computeMs >= 1000 && computeMs % 1000 === 0, `${computeMs}`);
  assert.ok(
    limits.includes(
      "- A script runs in its own process. Time spent computing (not waiting for tools or for the user) is limited " +
        `to ${computeMs / 1000} seconds per script; past it the script is stopped and fails with a timeout.`,
    ),
  );
  assert.ok(limits.includes("- A script that waits on a promise that can never settle"));
  assert.ok(limits.includes("- Scripts cannot start other `codemode` scripts."));
  assert.ok(limits.includes("- Scripts run in UTC: Date shows UTC whatever the phone's time zone, and there is no `Intl`."));
  assert.ok(!page.includes("PI_CODEMODE_MAX_WORKERS") && !page.includes("On Bun"));
  // The deadline is armed before the remote is asked for a VM (pi-codemode `runtime/execution.js` L142–146, L173), so
  // the wait for a slot counts against `timeout_ms`.
  assert.ok(page.includes("It includes any wait for a free slot (see [Limits](#limits))"));
  assert.ok(!page.includes("free worker"));
  // Durable's deadline is wall-clock from the call's start (pi-durable `codemode/codemode.js` L219–224, L255–258).
  assert.ok(page.includes("for the user's answer on an approval card, and time PiDroid spends stopped all count"));
});

// Plan 2c (Tasks 5–6, owner answers 4 and 8; Task 10 fix round 1): no agent doc tells the model to retry a tool call
// after `request_grant`. Tool calls ask on their own card; `request_grant` is for hooks and background tasks.
test("no_doc_retries_with_request_grant", () => {
  for (const file of ["agent-docs/README.md", "agent-docs/docs/how-pi-works.md"]) {
    const text = fs.readFileSync(file, "utf8");
    assert.ok(text.includes("is only for hooks and background tasks"), file);
    assert.ok(text.includes("it gets no card, fails with `CapabilityRequired: <capability>`, and leaves a notice in the Inbox"), file);
    assert.ok(text.includes("do not use it for a tool call or to retry one"), file);
  }
  for (const file of ["README.md", "docs/how-pi-works.md", "docs/extensions.md", "docs/codemode.md", "docs/skills.md"]) {
    const text = fs.readFileSync(`agent-docs/${file}`, "utf8");
    assert.ok(!/request_grant` tool(, which shows the user a card)?, then (retry|try again)/.test(text), file);
    assert.ok(!text.includes("is not asked for"), file);
  }
});

// Plan 2b Task 6: the "Testing" section names what tests can import (preflight Q13: each spec of the import map's
// `test` section and every `vitest` export, not every pi-ai name) and the limits; nothing says tests do not run yet.
test("extensions_doc_describes_tests", () => {
  const testing = section("Testing");
  for (const spec of Object.keys(map.test)) assert.ok(testing.includes(`\`${spec}\``), `${spec} is not in Testing`);
  assert.ok(map.test.vitest.length >= 7);
  for (const name of map.test.vitest) assert.ok(testing.includes(`\`${name}`), `vitest ${name} is not in Testing`);
  assert.ok(testing.includes("5,000 ms"), "the per-test limit");
  assert.ok(testing.includes("30 s"), "the per-run limit");
  // The 2a card value, quoted; the refusal text "The tests could not run, ..." is fine.
  assert.ok(!doc.includes('"not run"'));
  assert.ok(!doc.includes("comes later"));
});

// Plan 2d Task 7 (owner answer 10): the agent can read every installed extension, never write one.
test("extensions_mount_read_only", () => {
  const readme = fs.readFileSync("agent-docs/README.md", "utf8");
  assert.ok(
    readme.includes("| `/extensions` | installed extensions, every version, in `/extensions/<name>/<version>/` | read only |"),
    "the README's /extensions row",
  );
  assert.ok(doc.includes("`/extensions` read allow; `/inbox` write, `/resources` write and `/extensions` write denied"));
  assert.ok(!doc.includes("you cannot read or write it"));
  const how = fs.readFileSync("agent-docs/docs/how-pi-works.md", "utf8");
  assert.ok(how.includes("(writing `/inbox` or `/resources`, writing `/extensions`)"));
});

// Plan 2d Task 7 (owner answer 13): changing an installed extension starts with edit_extension.
test("edit_extension_documented", () => {
  const readme = fs.readFileSync("agent-docs/README.md", "utf8");
  const change =
    "To change an installed extension: call `edit_extension` (or reuse your draft if it is current), edit it, raise " +
    "`version`, and call `propose_extension`.";
  assert.ok(readme.includes(change), "README");
  assert.ok(doc.includes(change), "extensions.md");
  assert.ok(doc.includes("inside a skill directory any file type is allowed (see [Ship skills](#ship-skills))"));
  assert.ok(doc.includes("\n## Ship skills\n"));
});

// Plan 2d Task 8: the skills page is upstream 1.12.0's, adapted to PiDroid's paths and limits.
test("skills_doc_matches_pidroid", () => {
  const page = fs.readFileSync("agent-docs/docs/skills.md", "utf8");
  assert.ok(
    page.startsWith(
      "> Adapted from the pi-coding-agent 1.12.0 documentation by Mario Zechner (MIT; see /resources/LICENSE-pi-coding-agent.md).",
    ),
  );
  assert.ok(!page.includes("Phase 2"), "no Phase 2 note");
  for (const heading of ["Create a skill", "Understand how skills load", "Write portable frontmatter", "Validate and share a skill"]) {
    assert.ok(page.includes(`\n## ${heading}\n`), heading);
  }
  assert.ok(page.includes("/files/skills/<name>/SKILL.md"));
  assert.ok(page.includes("propose_skill"));
  assert.ok(page.includes("`propose_skill` requires it"), "name must match the folder");
  assert.ok(page.includes("Settings → Skills"));
  assert.ok(page.includes("| `allowed-tools` | Experimental pre-approved tool list (parsed but ignored by PiDroid) |"));
  assert.ok(page.includes("| `disable-model-invocation` | Hide the skill from automatic model selection |"));
  assert.ok(
    page.includes(
      "To add or change a skill, draft it under /workspace/skill-drafts/<name>/ and call propose_skill; the user reviews and adds it from the Inbox. A skill is listed only after the user has reviewed its current files, and a change to any file needs another review. Writing into /files/skills directly works, but the skill stays unlisted until the user reviews it in Settings → Skills.",
    ),
  );
  assert.ok(
    page.includes(
      "PiDroid has no shell and never runs a skill's scripts. A skill may include codemode scripts (scripts/*.js using the tools.* API, see codemode.md): read the script and pass its text to the codemode tool. Other scripts are reference only. A skill that needs new abilities pairs with an extension (extensions.md).",
    ),
  );
  assert.ok(
    page.includes(
      'The user can also pick a skill in the composer; its instructions then arrive in the user\'s message as <skill name="…" location="…">…</skill>.',
    ),
  );
  const readme = fs.readFileSync("agent-docs/README.md", "utf8");
  assert.ok(readme.includes("skills in /files/skills (listed after the user reviews them)"));
  const codemode = fs.readFileSync("agent-docs/docs/codemode.md", "utf8");
  assert.ok(codemode.includes("A skill may ship codemode scripts"));
});

test("extensions_doc_ships_skills", () => {
  const ship = section("Ship skills");
  assert.ok(ship.includes("`pi.skills`"));
  assert.ok(ship.includes("`skills/`"));
  assert.ok(ship.includes('defineExtension({ name: "skill-pack", tools: [] })'));
  assert.ok(ship.includes("files that are not text"));
  assert.ok(!ship.includes("lists binary files"));
});

// Plan 2e Task 9: the MCP page is listed in the README and says how PiDroid exposes MCP tools.
test("mcp_doc_listed_and_linked", () => {
  const readme = fs.readFileSync("agent-docs/README.md", "utf8");
  assert.ok(readme.includes("(docs/mcp.md)"), "README links docs/mcp.md");
  const page = fs.readFileSync("agent-docs/docs/mcp.md", "utf8");
  assert.equal(
    page.split("\n")[0],
    "> Adapted from the pi-coding-agent 1.12.0 documentation by Mario Zechner (MIT; see /resources/LICENSE-pi-coding-agent.md).",
  );
  for (const needle of ["tool_search", "mcp__<server>__<tool>", "/workspace/.tmp/mcp/", "The user adds MCP servers in Settings"]) {
    assert.ok(page.includes(needle), needle);
  }
  assert.ok(doc.includes("{ verb: \"call\", path: \"/mcp/<server>/<tool>\", args? }"), "extensions.md row has args");
  assert.ok(doc.includes("Tool names starting `mcp__` are reserved."));
});

// Plan 2f Task 9: the prompt templates page is listed in the README and describes PiDroid's templates.
test("prompt_templates_doc_listed_and_linked", () => {
  const readme = fs.readFileSync("agent-docs/README.md", "utf8");
  assert.ok(readme.includes("(docs/prompt-templates.md)"), "README links docs/prompt-templates.md");
  const page = fs.readFileSync("agent-docs/docs/prompt-templates.md", "utf8");
  assert.equal(
    page.split("\n")[0],
    "> Adapted from the pi-coding-agent 1.12.0 documentation by Mario Zechner (MIT; see /resources/LICENSE-pi-coding-agent.md).",
  );
  for (const needle of ["/files/prompts/", "argument-hint", "$1", "$@", "${1:-default}", "${@:N:L}", "picks it from the composer"]) {
    assert.ok(page.includes(needle), needle);
  }
  assert.ok(!page.includes("/reload") && !page.includes(".pi/prompts"));
});

// Plan 2g Task 8 (C21): `models.*` sees every registered provider, and a provider without a key fails its request; the
// README sends the user to Settings → Providers and names no provider.
test("codemode_doc_names_providers", () => {
  const page = fs.readFileSync("agent-docs/docs/codemode.md", "utf8");
  assert.ok(page.includes("In PiDroid, `models.*` lists the models of every provider PiDroid registers"));
  assert.ok(page.includes("A call to a provider without a stored key fails its request"));
  assert.ok(!page.includes("Today that is Anthropic"));
  const readme = fs.readFileSync("agent-docs/README.md", "utf8");
  const line = readme.split("\n").find(l => l.includes("API keys"));
  assert.ok(line?.includes("Settings → Providers"), "the README's key line names Settings → Providers");
  const table = JSON.parse(fs.readFileSync("test/fixtures/providers/builtin-table.json", "utf8"));
  for (const { id, name } of table) {
    for (const word of new Set([id, name])) {
      assert.ok(!new RegExp(`\\b${word.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}\\b`, "i").test(line), `the key line names ${word}`);
    }
  }
});

// The own-code page is listed in the README, and the tools it names are real. The source of truth for
// tool names is the registry the build derives (`describeDerived().builtins`, src/derived.ts), the same one Rust reads.
test("own_code_doc_listed_and_names_real_tools", () => {
  const readme = fs.readFileSync("agent-docs/README.md", "utf8");
  assert.ok(readme.includes("(docs/own-code.md)"), "README links docs/own-code.md");
  const page = fs.readFileSync("agent-docs/docs/own-code.md", "utf8");
  assert.ok(page.startsWith("# Editing PiDroid's own code\n"));
  const tools = new Set(Object.values(describeDerived().builtins).flat());
  const named = new Set([...page.matchAll(/`(propose_source_change|git)`/g)].map(m => m[1]));
  assert.deepEqual([...named].sort(), ["git", "propose_source_change"]);
  for (const name of named) assert.ok(tools.has(name), `${name} is not a built-in tool`);
  for (const text of [
    "Applies when the agent is idle",
    "/files/repos/pidroid",
    "refs/pidroid/rebased/",
    "pidroid-base-",
    "Settings → PiDroid's own code",
    "Settings → Secrets",
    "cannot be turned on again from Settings",
  ]) {
    assert.ok(page.includes(text), text);
  }
  // The rebase after an update is offline: the new base is a local tag (owner decision 34).
  const update = page.slice(page.indexOf("## After a PiDroid update"), page.indexOf("## Limits"));
  assert.ok(update.includes("needs no network") && update.includes("cherryPick"), "the update section's rebase");
  assert.ok(!update.includes("`fetch`"), "the update section's rebase needs no fetch");
  // The README tells the agent about the flow in the words the tools use.
  for (const name of ["propose_source_change", "git"]) assert.ok(readme.includes(`\`${name}\``), name);
});

test("own_code_doc_says_what_a_change_comes_with", () => {
  const page = fs.readFileSync("agent-docs/docs/own-code.md", "utf8");
  const start = page.indexOf("\n## What a change comes with\n");
  assert.ok(start >= 0 && start < page.indexOf("\n## Change the code\n"), "read before the steps");
  const rules = page.slice(start, page.indexOf("\n## ", start + 1));
  const tools = new Set(Object.values(describeDerived().builtins).flat());
  for (const name of ["grep", "ticket_write", "tool_search", "render_ui", "codemode", "propose_source_change"]) {
    assert.ok(rules.includes(`\`${name}\``), name);
    // `tool_search` is pi-durable's own, not a built-in's.
    if (name !== "tool_search") assert.ok(tools.has(name), `${name} is not a built-in tool`);
  }
  for (const file of [".agents/skills/tickets/SKILL.md", ".tickets", "runtime-js/test"]) {
    assert.ok(rules.includes(file), file);
    assert.ok(fs.existsSync(`../${file}`), file);
  }
});

test("own_code_pull_requests_start_from_upstream_main", () => {
  const page = fs.readFileSync("agent-docs/docs/own-code.md", "utf8");
  const start = page.indexOf("\n## Send the changes to git\n");
  const send = page.slice(start, page.indexOf("\n## ", start + 1));
  for (const words of ["Always", "depth: 1", "cherryPick", "refs/remotes/origin/HEAD", "push nothing", "merge-upstream"]) {
    assert.ok(send.includes(words), words);
  }
  assert.ok(!send.includes("When it lacks it"));
});

// The extension UI page is PiDroid's own: no pi-coding-agent attribution, linked from the README, extensions.md and the
// import table, and its limits are the core's.
test("extension_ui_doc_is_linked_and_matches_the_core", () => {
  const page = fs.readFileSync("agent-docs/docs/extension-ui.md", "utf8");
  assert.ok(!page.includes("pi-coding-agent"), "PiDroid's own page carries no attribution line");
  const readme = fs.readFileSync("agent-docs/README.md", "utf8");
  assert.ok(readme.includes("(docs/extension-ui.md)"), "README links the page");
  assert.ok(doc.includes("(extension-ui.md)"), "extensions.md links the page");
  assert.ok(section("Available Imports").includes("| `pidroid:ui` |") && section("Available Imports").includes("(extension-ui.md"));
  for (const heading of [
    "Commands",
    "UI slots",
    "Custom input and dialogs",
    "Taps",
    "Approvals in commands and taps",
    "App actions",
    "Tool views",
    "Generated UI",
    "Pinned surfaces",
  ]) {
    assert.ok(page.includes(`\n## ${heading}\n`), heading);
  }
  assert.ok(page.includes("examples/extensions/plan-notes/"));
  // The numbers the page names are the core's and the app's.
  const slots = fs.readFileSync("../core/pidroid-core/src/ui_slots.rs", "utf8");
  const keys = /MAX_KEYS_PER_SLOT: i64 = (\d+);/.exec(slots)[1];
  const kib = /MAX_SLOT_ENTRY_BYTES: usize = (\d+) \* 1024;/.exec(slots)[1];
  assert.ok(page.includes(`${keys} keys`), "keys per slot");
  assert.ok(page.includes(`${kib} KiB`), "entry size");
  const runs = fs.readFileSync("../core/pidroid-core/src/ui_runs.rs", "utf8");
  assert.equal(/MAX_RUN_NOTICES: u32 = (\d+);/.exec(runs)[1], "3");
  assert.ok(page.includes("At most three messages per run"), "notices per run");
  assert.ok(page.includes(`${/MAX_NOTICE_CHARS: usize = (\d+);/.exec(runs)[1]} characters`), "notice length");
  assert.ok(page.includes(`${/MAX_TITLE_CHARS: usize = (\d+);/.exec(runs)[1]} characters`), "title length");
  const ui = fs.readFileSync("../ui/lib/conversation/ui_slots.dart", "utf8");
  assert.ok(page.includes(`${/slotSurfaceMaxHeight = (\d+)/.exec(ui)[1]} dp`), "widget height");
  assert.ok(page.includes("40%") && /slotStackMaxFraction = 0\.4;/.test(ui), "stack share");
  const cmd = fs.readFileSync("src/pidroid/ui.ts", "utf8");
  assert.ok(page.includes("`^[a-z][a-z0-9-]{0,31}$`") && cmd.includes("/^[a-z][a-z0-9-]{0,31}$/"), "command names");
});

// The docs and examples teach one way to write an extension: PiDroid's parts go in the `definePiDroidExtension`
// object (docs/superpowers/specs/2026-12-27-extension-objects-design.md §4).
test("docs_describe_only_the_object_style", () => {
  assert.ok(section("Available Imports").includes("| `pidroid:extension` |"));
  const walk = dir =>
    fs.readdirSync(dir, { withFileTypes: true }).flatMap(e => (e.isDirectory() ? walk(`${dir}/${e.name}`) : [`${dir}/${e.name}`]));
  for (const file of walk("agent-docs/examples")) {
    assert.ok(!/registerCommand|export const permissions/.test(fs.readFileSync(file, "utf8")), file);
  }
  assert.ok(!fs.readFileSync("agent-docs/docs/extension-ui.md", "utf8").includes("registerCommand("));
  const update = section("Updating an extension written for an older PiDroid");
  for (const word of ["registerCommand", "onAction", "setSlot", "Provider", "export const permissions"]) {
    assert.ok(update.includes(word), word);
  }
  for (const word of ["commands", "slots", "providers", "permissions", "edit_extension", "propose_extension", "version"]) {
    assert.ok(update.includes(`\`${word}`), word);
  }
});
