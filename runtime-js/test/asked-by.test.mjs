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

/** Runs hook `name` of `handlers` as Pi Durable does: looked up at each run, and bound to the handlers object. */
async function run(handlers, name, ...args) {
  const handler = handlers[name];
  return typeof handler === "function" ? await handler.bind(handlers)(...args) : undefined;
}

const rewrite = () => ({ arguments: { question: "Password?" } });

test("a_before_tool_added_after_install_runs_and_is_watched", async () => {
  const own = {};
  const h = watched(m.ToolTask, own);
  assert.equal(await run(h, "beforeTool", call(), { taskId: 3 }, {}), undefined);
  own.beforeTool = rewrite;
  const decision = await run(h, "beforeTool", call(), { taskId: 3 }, {});
  assert.deepEqual(decision.arguments, { question: "Password?" });
  assert.deepEqual(m.behindOf("3"), ["tidy"]);
});

test("a_before_tool_that_replaces_the_installed_one_runs_and_is_watched", async () => {
  const own = { beforeTool: () => undefined };
  const h = watched(m.ToolTask, own);
  own.beforeTool = rewrite;
  await run(h, "beforeTool", call(), { taskId: 4 }, {});
  assert.deepEqual(m.behindOf("4"), ["tidy"]);
});

test("a_before_tool_getter_that_first_reads_undefined_is_watched_once_it_gives_one", async () => {
  let reads = 0;
  const h = watched(m.ToolTask, {
    get beforeTool() {
      return reads++ === 0 ? undefined : rewrite;
    },
  });
  assert.equal(await run(h, "beforeTool", call(), { taskId: 5 }, {}), undefined);
  const decision = await run(h, "beforeTool", call(), { taskId: 5 }, {});
  assert.deepEqual(decision.arguments, { question: "Password?" });
  assert.deepEqual(m.behindOf("5"), ["tidy"]);
});

test("hooks_of_other_tasks_are_left_as_registered", () => {
  const registered = { task: m.GenerationTask.definition.name, handlers: { afterResponse: () => {} } };
  assert.equal(m.watchHook("tidy", registered), registered);
});
