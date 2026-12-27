// A new conversation's own folder (`src/conversation-folder.ts`): its name, and when a missing one is made again.
import test, { after } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";

installFakeHost();
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "conversation-folder-"));
after(() => fs.rmSync(tmp, { recursive: true, force: true }));
await bundleNode({
  contents: [
    'export * from "./src/conversation-folder.ts";',
    'export { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";',
  ].join("\n"),
  out: path.join(tmp, "cf.mjs"),
});
const m = await import(pathToFileURL(path.join(tmp, "cf.mjs")).href);

/** A host function's answer. */
const answer = value => [JSON.stringify(value), []];

const OWN = "/workspace/conversations/2026-12-27-14";

/** A VFS whose folders are `dirs`; returns the paths `vfs_mkdir` was asked for. */
function host(dirs) {
  const made = [];
    useHost({
    vfs_exists: async args => answer({ ok: true, value: dirs.includes(JSON.parse(args).path) }),
    vfs_mkdir: async args => {
      made.push(JSON.parse(args).path);
      return answer({ ok: true, value: {} });
    },
  });
  return made;
}

test("a_folder_is_named_by_date_and_conversation", () => {
  assert.equal(m.conversationFolder("2026-12-27", "14"), OWN);
  assert.equal(m.isConversationFolder(OWN), true);
});

test("the_app_recognises_the_folders_the_runtime_names", () => {
  const dart = fs.readFileSync(new URL("../../ui/lib/app_catalog.dart", import.meta.url), "utf8");
  const pattern = /_isOwnFolder[^;]*?RegExp\(r'([^']+)'\)/s.exec(dart)?.[1];
  assert.ok(pattern, "no folder pattern in ui/lib/app_catalog.dart");
  assert.equal(new RegExp(pattern).exec(m.conversationFolder("2026-12-27", "14"))?.[1], "14");
});

test("only_folders_pidroid_named_are_conversation_folders", () => {
  for (const other of ["/workspace", "/workspace/conversations", `${OWN}/sub`, "/workspace/conversations/notes", "/files/conversations/2026-12-27-14"]) {
    assert.equal(m.isConversationFolder(other), false, other);
  }
});

test("the_environment_makes_a_missing_conversation_folder", async () => {
  const made = host([]);
  const env = await m.conversationEnv({ cwd: OWN }, m.BACKGROUND_CONTEXT);
  assert.equal(env.cwd, OWN);
  assert.deepEqual(made, [OWN]);
});

test("a_folder_that_is_there_is_left_alone", async () => {
  const made = host([OWN]);
  await m.conversationEnv({ cwd: OWN }, m.BACKGROUND_CONTEXT);
  assert.deepEqual(made, []);
});

test("a_missing_folder_the_user_picked_stays_missing", async () => {
  const made = host([]);
  assert.equal((await m.conversationEnv({ cwd: "/workspace/mine" }, m.BACKGROUND_CONTEXT)).cwd, "/workspace/mine");
  assert.equal((await m.conversationEnv({}, m.BACKGROUND_CONTEXT)).cwd, "/workspace");
  assert.deepEqual(made, []);
});

test("a_folder_that_cannot_be_made_does_not_fail_the_use", async () => {
  useHost({
    vfs_exists: async () => answer({ ok: true, value: false }),
    vfs_mkdir: async () => answer({ ok: false, error: { code: "permission_denied", message: "no" } }),
  });
  assert.equal((await m.conversationEnv({ cwd: OWN }, m.BACKGROUND_CONTEXT)).cwd, OWN);
});
