// The git tool as the agent has it, over a Node-backed `ExecutionEnv`, for tests that check its work with real git.
import { after } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";
import { installNativeBytes } from "./native-bytes.mjs";

installFakeHost();
installNativeBytes();
useHost({});
export const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "git-harness-"));
after(() => fs.rmSync(tmp, { recursive: true, force: true }));
// Built as the agent is, so isomorphic-git has its patches.
await bundleNode({
  agent: true,
  nodeExternal: true,
  entry: "src/builtins/git/probe.ts",
  contents: [
    'export { Git } from "./index.ts";',
    'export { newObjects } from "./trees.ts";',
    'export { UNTRUSTED_FRAME } from "../../approvals.ts";',
    'export { default as iso } from "isomorphic-git";',
    'export { NodeExecutionEnv } from "@earendil-works/pi-durable/env/node";',
    'export { BACKGROUND_CONTEXT, withAbortSignal } from "@earendil-works/chord/context";',
  ].join("\n"),
  out: path.join(tmp, "tool.mjs"),
});
export const m = await import(pathToFileURL(path.join(tmp, "tool.mjs")).href);
const tool = m.Git.tools.find(t => t.name === "git");
export const env = new m.NodeExecutionEnv({ cwd: tmp });
let n = 0;
/** A path where nothing is. */
export const fresh = () => path.join(tmp, `d${n++}`);

/** Runs the tool and gives its text, its value, and what a script gets beside that. */
export async function run(op, dir, args = {}, { on = env, signal, details = async () => {}, caller } = {}) {
  const context = signal === undefined ? m.BACKGROUND_CONTEXT : m.withAbortSignal(signal, m.BACKGROUND_CONTEXT);
  const res = await tool.execute({ op, dir, args }, { env: on, details, caller }, context);
  const text = res.output.map(o => o.text).join("");
  let value;
  try {
    value = JSON.parse(text);
  } catch {}
  // A list has a note before it in the text.
  const { result, ...rest } = res.structuredOutput ?? {};
  return { text, value: value ?? result, isError: res.isError === true, ...rest };
}

/** The text of the result of a call that `signal` stops: what Durable writes, and what the tool's hook makes of it. */
export async function stoppedText(op, dir, args, { on = env, signal, parent }) {
  const taskId = `t${n++}`;
  const context = m.withAbortSignal(signal, m.BACKGROUND_CONTEXT);
  await assert.rejects(tool.execute({ op, dir, args }, { env: on, details: async () => {}, taskId }, context), /stopped|aborted/);
  const { afterTool } = m.Git.hooks[0].handlers;
  const after = (call, id) => {
    const result = { output: [], isError: true, diagnostics: [{ severity: "error", code: "aborted", message: "aborted" }] };
    return ((afterTool(call, result, { taskId: id }, context)) ?? result).output.map(o => o.text).join("");
  };
  const text = after({ name: "git", id: "c", ...(parent === undefined ? {} : { parent: { taskId: parent, callId: "p" } }) }, taskId);
  if (parent !== undefined) assert.equal(after({ name: "script", id: "p" }, parent), text);
  return text;
}

/** `run` of a call that has to succeed; gives its value. */
export async function good(...args) {
  const r = await run(...args);
  assert.equal(r.isError, false, r.text);
  return r.value;
}

/** An `ExecutionEnv` that calls `seen(name, path)` before each call of a function of `names`. */
export function watched(seen, names = ["writeFile", "appendFile", "renameFile", "remove", "readBinaryFile", "openBinaryReader"]) {
  const on = Object.create(env);
  for (const name of names) {
    on[name] = async (p, ...rest) => {
      await seen(name, name === "renameFile" ? rest[0] : p);
      return env[name](p, ...rest);
    };
  }
  return on;
}

/** Long enough that files written after it have another time than those before. */
export const tick = () => new Promise(resolve => setTimeout(resolve, 20));
