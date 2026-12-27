// The `working-folder` built-in: its one-line section names the conversation's folder, except the default `/workspace`.
import test, { after } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost } from "./fake-host.mjs";

installFakeHost();
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "working-folder-"));
after(() => fs.rmSync(tmp, { recursive: true, force: true }));
await bundleNode({
  contents: [
    'export { WorkingFolder } from "./src/builtins/working-folder/index.ts";',
    'export { VfsExecutionEnv } from "./src/vfs-env.ts";',
    'export { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";',
  ].join("\n"),
  out: path.join(tmp, "wf.mjs"),
});
const m = await import(pathToFileURL(path.join(tmp, "wf.mjs")).href);
const section = m.WorkingFolder.sections.find(s => s.key === "working_folder");
const render = cwd => section.render({ env: cwd === undefined ? undefined : new m.VfsExecutionEnv(cwd) }, m.BACKGROUND_CONTEXT);

test("names_a_folder_other_than_the_workspace", async () => {
  assert.equal(m.WorkingFolder.name, "working-folder");
  assert.equal(await render("/files/repos/x"), "Working folder: /files/repos/x. Relative paths in tools resolve here.");
  assert.equal(await render("/workspace"), undefined);
  assert.equal(await render(undefined), undefined);
});

test("says_where_to_put_files_other_conversations_need", async () => {
  assert.equal(
    await render("/workspace/conversations/2026-12-27-14"),
    "Working folder: /workspace/conversations/2026-12-27-14. Relative paths in tools resolve here. " +
      "Other conversations' folders are beside it. Put files to keep or share between conversations at the top of " +
      "/workspace or in /files.",
  );
});
