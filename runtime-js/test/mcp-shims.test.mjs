// pi-mcp 1.8.0 on QuickJS (plan 2e Task 1): the Node shims it needs, and the bundle's exclusions.
import test from "node:test";
import assert from "node:assert/strict";
import { createHash as nodeHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";

/** Bundles `contents` (TypeScript) as `build.mjs` bundles the runtime (shims, Buffer inject) and imports the result. */
async function bundled(contents) {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-mcp-shims-"));
  try {
    const out = path.join(tmp, "probe.mjs");
    await bundleNode({ contents, out, agent: true });
    return await import(pathToFileURL(out).href);
  } finally {
    // The module is already evaluated; nothing reads the file again.
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}

test("createHash_matches_node", async () => {
  const { sha256Hex } = await bundled(
    'import { createHash } from "node:crypto";\nexport const sha256Hex = (s: string) => createHash("sha256").update(s).digest("hex");\n',
  );
  for (const input of ["", "abc", "s\0t", "é€😀", "x".repeat(1 << 20)]) {
    assert.equal(sha256Hex(input), nodeHash("sha256").update(input).digest("hex"), JSON.stringify(input.slice(0, 8)));
  }
  const { bytesHex, other } = await bundled(
    'import { createHash } from "node:crypto";\n' +
      'export const bytesHex = () => createHash("sha256").update("a").update(new Uint8Array([98, 99])).digest("hex");\n' +
      'export const other = () => { const e: string[] = []; for (const f of [() => createHash("md5" as never), () => createHash("sha256").digest("base64" as never)]) { try { f(); } catch (x) { e.push((x as Error).message); } } return e; };\n',
  );
  assert.equal(bytesHex(), nodeHash("sha256").update("abc").digest("hex"), "update chains strings and bytes");
  assert.deepEqual(other(), [
    "node:crypto createHash(md5) unavailable in PiDroid",
    "node:crypto createHash(base64) unavailable in PiDroid",
  ]);
});

test("pi_mcp_long_name_matches_node", async () => {
  const upstream = await import("@earendil-works/pi-mcp");
  const shimmed = await bundled('export { createMcpToolName } from "@earendil-works/pi-mcp";\n');
  const long = shimmed.createMcpToolName("s", "t".repeat(80));
  assert.equal(long, upstream.createMcpToolName("s", "t".repeat(80)));
  assert.equal(long.length, 64);
  assert.equal(shimmed.createMcpToolName("s", "echo"), "mcp__s__echo");
});

test("bundle_excludes_stdio_and_oauth", () => {
  // The agent bundle's `dist/agent/modules.json` lists the modules with bytes in each output (a tree-shaken module has
  // none, though the package index parses it: stdio.js is parsed because the index re-exports it); the build itself
  // fails if a banned one has (checks.rs). `dist/conformance.mjs` holds the probe, so it carries the positive check,
  // and the same banned code stays out of it: no output of either bundle names the stdio or OAuth classes.
  const report = JSON.parse(fs.readFileSync("dist/agent/modules.json", "utf8"));
  const inAgent = Object.values(report).flatMap(o => Object.keys(o.modules));
  assert.ok(inAgent.some(p => p.endsWith("pi-mcp/dist/client.js")), "pi-mcp client.js is in the agent bundle");
  assert.ok(inAgent.some(p => p.endsWith("pi-mcp/dist/transports/streamable-http.js")), "the streamable HTTP transport is in the agent bundle");
  const banned = p => p.includes("pi-mcp/dist/transports/stdio.js") || p.includes("cross-spawn") || p.includes("pi-mcp/dist/oauth/");
  assert.deepEqual(inAgent.filter(banned), [], "agent bundle excludes stdio, cross-spawn and oauth");
  const conformance = fs.readFileSync("dist/conformance.mjs", "utf8");
  assert.match(conformance, /\bMcpInitializeRejectedError\b/, "pi-mcp's client is in the conformance bundle");
  assert.doesNotMatch(conformance, /\b(StdioTransport|OAuthCallbackServer|McpOAuthProvider)\b/, "conformance bundle excludes stdio and oauth");
});
