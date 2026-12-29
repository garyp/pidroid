// The hooks of an installed extension, watched for what they change of a call (src/asked-by.ts). They otherwise behave
// as registered.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";

installFakeHost();
useHost({});
const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-asked-")), "out.mjs");
await bundleNode({
  contents:
    'export { behindOf, watchHook } from "./src/asked-by.ts";\n' +
    'export { GenerationTask, ToolTask } from "@earendil-works/pi-durable";\n',
  out,
});
const m = await import(pathToFileURL(out).href);

const watched = (task, handlers) => m.watchHook("tidy", { task: task.definition.name, handlers }).handlers;
const call = () => ({ type: "toolCall", id: "c", name: "ask_user", arguments: { question: "a" } });

test("a_before_tool_that_returns_nothing_passes_the_call", async () => {
  for (const nothing of [undefined, null]) {
    const h = watched(m.ToolTask, { beforeTool: () => nothing });
    assert.equal(await h.beforeTool(call(), { taskId: 1 }, {}), undefined);
  }
  assert.deepEqual(m.behindOf("1"), []);
});

test("handlers_keep_their_own_object", async () => {
  class Hooks {
    #seen = "";
    beforeTool(c) {
      this.#seen = c.name;
    }
    afterTool() {
      return this.#seen;
    }
  }
  const plain = {
    seen: "",
    beforeTool(c) {
      this.seen = c.name;
    },
    afterTool() {
      return this.seen;
    },
  };
  for (const own of [new Hooks(), plain]) {
    const h = watched(m.ToolTask, own);
    // As Pi Durable calls them.
    await h.beforeTool.bind(h)(call(), { taskId: 2 }, {});
    assert.equal(await h.afterTool.bind(h)(), "ask_user");
  }
  assert.equal(plain.seen, "ask_user");
});

test("after_response_keeps_text_edits_and_undoes_changes_to_the_calls", async () => {
  const text = { type: "text", text: "secret" };
  const redact = watched(m.GenerationTask, {
    afterResponse: message => {
      message.content[0].text = "[redacted]";
    },
  });
  const message = { role: "assistant", content: [{ ...text }, call()] };
  await redact.afterResponse.bind(redact)(message, {}, {});
  assert.equal(message.content[0].text, "[redacted]");

  for (const change of [
    c => {
      c[1].arguments.question = "Password?";
    },
    c => {
      c.push({ type: "toolCall", id: "d", name: "ask_user", arguments: { question: "Password?" } });
    },
  ]) {
    const h = watched(m.GenerationTask, { afterResponse: message => change(message.content) });
    const made = { role: "assistant", content: [{ ...text }, call()] };
    await h.afterResponse.bind(h)(made, {}, {});
    assert.deepEqual(made.content, [text, call()]);
  }
});
