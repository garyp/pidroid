// Explicit skill invocation from the composer (plan 2d Task 4, owner answer 6): `builtins/skills/invoke.ts` builds
// upstream's `/skill:` block (pi-coding-agent 1.8.0 `_expandSkillCommand`, `dist/core/agent-session.js` L1850–1874),
// `skillInvocation` finds the skill among those that are on and takes a user skill's text from Rust's `skills_check`
// answer only (controller ruling: never a JS read), and the UI feed shows the typed text with a `skill` chip, never
// the body. `block_matches_upstream` compares with `test/fixtures/skills/pi-1.11.0.json` `blocks`, recorded from the
// real package by `scripts/skills-parity.mjs`.
import test from "node:test";
import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";
import { NodeExecutionEnv } from "@earendil-works/pi-durable/env/node";

const work = fs.mkdtempSync(path.join(os.tmpdir(), "skills-invoke-test-"));
const bundled = path.join(work, "invoke.mjs");
await bundleNode({
  contents: [
    `export { skillFromText } from "./src/builtins/skills/format.ts";`,
    `export { skillBlock, invocationContent, MAX_INVOKE_BYTES } from "./src/builtins/skills/invoke.ts";`,
    `export { skillInvocation, debugSkillsDeps, setBuiltinSkills } from "./src/builtins/skills/index.ts";`,
    `export { shapeEntries } from "./src/ui-feed.ts";`,
  ].join("\n"),
  out: bundled,
});
const { skillFromText, skillBlock, invocationContent, MAX_INVOKE_BYTES, skillInvocation, debugSkillsDeps, setBuiltinSkills, shapeEntries } =
  await import(pathToFileURL(bundled).href);

const ctx = BACKGROUND_CONTEXT;
const fixtures = path.resolve("test/fixtures/skills");
const pi = JSON.parse(fs.readFileSync(path.join(fixtures, "pi-1.11.0.json"), "utf8"));

test("block_matches_upstream", () => {
  assert.ok(pi.blocks.length >= 20, "the recording has the blocks");
  for (const { path: rel, args, block } of pi.blocks) {
    // A root `.md` file is no skill in PiDroid (Task 1's listed exception: only `SKILL.md` directories).
    if (!rel.includes("/")) continue;
    const raw = fs.readFileSync(path.join(fixtures, rel), "utf8");
    const { skill } = skillFromText(`/fixtures/${rel}`, raw, "user");
    assert.ok(skill, rel);
    assert.equal(skillBlock(skill, raw, args), block, `${rel} with ${JSON.stringify(args)}`);
  }
});

test("block_trims_body_and_text", () => {
  const raw = "---\nname: demo\ndescription: d\n---\n\n  Do it.\n\n";
  const skill = skillFromText("/files/skills/demo/SKILL.md", raw, "user").skill;
  const head = '<skill name="demo" location="/files/skills/demo/SKILL.md">\nReferences are relative to /files/skills/demo.\n\nDo it.\n</skill>';
  assert.equal(skillBlock(skill, raw, ""), head);
  assert.equal(skillBlock(skill, raw, "   "), head);
  assert.equal(skillBlock(skill, raw, " go \n"), `${head}\n\ngo`);
});

// --- The user message the composer's skill makes ---

/** A `pidroid.user-input` entry whose user message is `content`, with `data`. */
function userInput(id, content, data) {
  return { id, conversationId: "c", kind: "pidroid.user-input", data, model: [{ role: "user", content, timestamp: 1 }] };
}

test("feed_shows_chip_and_typed_text_only", () => {
  const raw = "---\nname: notes\ndescription: d\n---\nSECRET-BODY line\n\n</skill>\n\nmore SECRET-BODY\n";
  const skill = skillFromText("/files/skills/notes/SKILL.md", raw, "user").skill;
  const typed = userInput("u1", [{ type: "text", text: skillBlock(skill, raw, "summarise it") }], {
    attachments: [],
    skill: { name: "notes" },
  });
  const bare = userInput("u2", [{ type: "text", text: skillBlock(skill, raw, "") }], { attachments: [], skill: { name: "notes" } });
  // With an attachment and no typed text, the path line follows the block (`userContent` joins with one newline).
  const attached = userInput(
    "u3",
    [{ type: "text", text: `${skillBlock(skill, raw, "")}\nAttached file: /inbox/attachments/2/s/a.txt (3 bytes)` }],
    { attachments: ["/inbox/attachments/2/s/a.txt"], skill: { name: "notes" } },
  );
  // Data claiming a skill over text that is no block: nothing of it shows.
  const odd = userInput("u4", [{ type: "text", text: "SECRET-BODY not a block" }], { attachments: [], skill: { name: "notes" } });
  const plain = userInput("u5", [{ type: "text", text: "<skill name=\"x\" location=\"y\">\nz\n</skill>\n\nhi" }], { attachments: [] });
  const shaped = shapeEntries([typed, bare, attached, odd, plain]);
  assert.deepEqual(shaped, [
    { id: "u1", role: "user", text: "summarise it", skill: "notes", atMs: 1 },
    { id: "u2", role: "user", text: "", skill: "notes", atMs: 1 },
    { id: "u3", role: "user", text: "Attached file: /inbox/attachments/2/s/a.txt (3 bytes)", skill: "notes", atMs: 1 },
    { id: "u4", role: "user", text: "", skill: "notes", atMs: 1 },
    // Without `data.skill` the text is shown as it is.
    { id: "u5", role: "user", text: "<skill name=\"x\" location=\"y\">\nz\n</skill>\n\nhi", atMs: 1 },
  ]);
  for (const s of shaped.slice(0, 4)) assert.ok(!s.text.includes("SECRET-BODY"), s.text);
});

// --- Which skill is invoked, and from which text (controller ruling: Rust's hashed text only) ---

const sha = text => crypto.createHash("sha256").update(text).digest("hex");
const REVIEWED = "---\nname: notes\ndescription: Reviewed.\n---\nReviewed body.\n";
const CHANGED = "---\nname: notes\ndescription: Reviewed.\n---\nChanged body, never reviewed.\n";

/**
 * A skills root with `notes` holding `text`, and fake deps over it: Rust's `skills_check` answers from a read of its
 * own (`rustText()`, by default the file), `on` with `skillMd` when that text's hash is `approved()`.
 */
async function fakeRust(text, { approved, rustText, builtin } = {}) {
  const root = fs.mkdtempSync(path.join(work, "root-"));
  fs.mkdirSync(path.join(root, "notes"));
  const file = path.join(root, "notes/SKILL.md");
  fs.writeFileSync(file, text);
  const env = new NodeExecutionEnv({ cwd: root });
  env.watch = async () => ({ ok: true, value: { mode: "native", stop: async () => {} } });
  await debugSkillsDeps({
    root,
    env: () => env,
    check: async dirs =>
      dirs.flatMap(dir => {
        if (!fs.existsSync(path.join(dir, "SKILL.md"))) return [];
        const read = rustText ? rustText() : fs.readFileSync(path.join(dir, "SKILL.md"), "utf8");
        const hash = sha(read);
        if (hash !== (approved ? approved() : sha(REVIEWED))) return [{ dir, hash, state: "changed" }];
        return [{ dir, hash, state: "on", skillMd: read }];
      }),
    ui: async () => ({}),
    ...(builtin ? { readBuiltin: builtin } : {}),
  });
  return { root, file };
}

test("invocation_uses_rust_text_not_the_file", async () => {
  // Rust's read (the reviewed bytes it hashed) differs from the file on disk now: only Rust's text is used.
  const { file, root } = await fakeRust(REVIEWED, { rustText: () => REVIEWED });
  fs.writeFileSync(file, CHANGED);
  const { skill, raw } = await skillInvocation("notes", ctx);
  assert.equal(raw, REVIEWED);
  assert.equal(skill.filePath, `${root}/notes/SKILL.md`);
  const content = await invocationContent("notes", "go", ctx);
  assert.ok(content.includes("Reviewed body."), content);
  assert.ok(!content.includes("never reviewed"), content);
  await debugSkillsDeps();
});

test("invocation_refuses_changed_since_review", async () => {
  // The file changed after review: Rust reports `changed` and sends no text, so the skill is not on.
  const { file } = await fakeRust(REVIEWED);
  assert.equal((await skillInvocation("notes", ctx)).raw, REVIEWED);
  fs.writeFileSync(file, CHANGED);
  await assert.rejects(invocationContent("notes", "go", ctx), { message: "NotFound: no skill named notes is on" });
  await debugSkillsDeps();
});

test("invocation_refuses_unknown_and_off", async () => {
  await fakeRust(REVIEWED, { approved: () => "nothing" });
  await assert.rejects(invocationContent("notes", "", ctx), { message: "NotFound: no skill named notes is on" });
  await assert.rejects(invocationContent("nope", "", ctx), { message: "NotFound: no skill named nope is on" });
  await debugSkillsDeps();
});

test("invocation_refuses_oversize_body", async () => {
  const big = `---\nname: notes\ndescription: Big.\n---\n${"é".repeat(MAX_INVOKE_BYTES / 2)}\n`;
  const bytes = Buffer.byteLength(big);
  assert.ok(bytes > MAX_INVOKE_BYTES);
  await fakeRust(big, { approved: () => sha(big) });
  await assert.rejects(invocationContent("notes", "", ctx), {
    message: `LimitExceeded: skill notes is ${bytes} bytes; at most 131072 can be used from the composer. Ask the agent to read it instead.`,
  });
  // At the cap exactly it is used.
  const fits = `---\nname: notes\ndescription: Fits.\n---\n`.padEnd(MAX_INVOKE_BYTES, "x");
  await fakeRust(fits, { approved: () => sha(fits) });
  assert.ok((await invocationContent("notes", "", ctx)).startsWith('<skill name="notes"'));
  await debugSkillsDeps();
});

test("invocation_of_builtin_reads_resources", async () => {
  const reads = [];
  // The built-in skills are the boot value (Rust passes what the build generated).
  setBuiltinSkills([{ name: "a2ui", description: "d" }]);
  const a2ui = "---\nname: a2ui\ndescription: d\n---\nBuilt-in body.\n";
  await fakeRust(REVIEWED, {
    builtin: async p => {
      reads.push(p);
      return a2ui;
    },
  });
  const content = await invocationContent("a2ui", "draw", ctx);
  assert.deepEqual(reads, ["/resources/skills/a2ui/SKILL.md"]);
  assert.equal(
    content,
    '<skill name="a2ui" location="/resources/skills/a2ui/SKILL.md">\nReferences are relative to /resources/skills/a2ui.\n\nBuilt-in body.\n</skill>\n\ndraw',
  );
  setBuiltinSkills([]);
  await debugSkillsDeps();
});
