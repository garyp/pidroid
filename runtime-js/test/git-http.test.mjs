// The isomorphic-git `http` adapter (`src/builtins/git/http.ts`) against a loopback `git http-backend` server.
import test, { after } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { randomBytes } from "node:crypto";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { startGitServer } from "./fixtures/git-server.mjs";

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "git-http-"));
const bundled = path.join(tmp, "git-http.mjs");
// Built as the agent is, so isomorphic-git has its patches.
await bundleNode({
  agent: true,
  nodeExternal: true,
  contents: [
    'export { fetchHttp } from "./src/builtins/git/http.ts";',
    'export { default as git } from "isomorphic-git";',
  ].join("\n"),
  out: bundled,
});
const m = await import(pathToFileURL(bundled).href);
const server = await startGitServer({ repos: ["demo"] });
after(async () => {
  await server.close();
  fs.rmSync(tmp, { recursive: true, force: true });
});

test("clone_commit_push_round_trip", async () => {
  const dir = path.join(tmp, "clone");
  const http = m.fetchHttp(new AbortController().signal);
  const url = `${server.url}/demo.git`;
  await m.git.clone({ fs, http, dir, url, ref: "main", singleBranch: true });
  assert.equal(fs.readFileSync(path.join(dir, "README.md"), "utf8"), "# demo\n");
  await m.git.branch({ fs, dir, ref: "feature", checkout: true });
  fs.writeFileSync(path.join(dir, "a.txt"), "hello\n");
  await m.git.add({ fs, dir, filepath: "a.txt" });
  const oid = await m.git.commit({ fs, dir, message: "add a", author: { name: "T", email: "t@example.com" } });
  await m.git.push({ fs, http, dir, url, ref: "feature" });
  const refs = await server.refs("demo");
  assert.equal(refs.get("refs/heads/feature"), oid);
  for (const r of server.requests) assert.equal(r.headers.authorization, undefined);
});

test("github_origin_gets_the_placeholder_and_others_do_not", async () => {
  const seen = [];
  const realFetch = globalThis.fetch;
  globalThis.fetch = async (url, init) => {
    seen.push({ url: String(url), headers: init.headers, signal: init.signal });
    return new Response("ok", { status: 200, statusText: "OK", headers: { "X-Thing": "1" } });
  };
  try {
    const signal = new AbortController().signal;
    const http = m.fetchHttp(signal);
    const res = await http.request({ url: "https://github.com/o/r.git/info/refs?service=git-upload-pack", method: "GET", headers: {} });
    assert.equal(seen[0].headers.authorization, "Basic pidroid-secret:github-token");
    assert.equal(seen[0].signal, signal);
    assert.equal(res.statusCode, 200);
    assert.equal(res.headers["x-thing"], "1");
    const chunks = [];
    for await (const c of res.body) chunks.push(c);
    assert.equal(new TextDecoder().decode(chunks[0]), "ok");
    await http.request({ url: "https://github.com.evil.test/x", method: "GET", headers: { Authorization: "Basic abc" } });
    await http.request({ url: "https://api.github.com/x", method: "GET", headers: {} });
    await http.request({ url: "http://github.com/x", method: "GET", headers: {} });
    assert.equal(seen[1].headers.authorization, undefined);
    assert.equal(seen[1].headers.Authorization, undefined);
    assert.equal(seen[2].headers.authorization, undefined);
    assert.equal(seen[3].headers.authorization, undefined);
  } finally {
    globalThis.fetch = realFetch;
  }
});

test("request_body_is_collected_into_one_buffer", async () => {
  const realFetch = globalThis.fetch;
  let body;
  globalThis.fetch = async (_url, init) => { body = init.body; return new Response("", { status: 200 }); };
  try {
    const http = m.fetchHttp(new AbortController().signal);
    async function* parts() { yield new Uint8Array([1, 2]); yield new Uint8Array([3]); }
    await http.request({ url: "http://x.test/", method: "POST", headers: {}, body: parts() });
    assert.ok(body instanceof Uint8Array);
    assert.deepEqual([...body], [1, 2, 3]);
  } finally {
    globalThis.fetch = realFetch;
  }
});

test("aborted_signal_rejects", async () => {
  const ac = new AbortController();
  ac.abort();
  const http = m.fetchHttp(ac.signal);
  await assert.rejects(http.request({ url: `${server.url}/demo.git/info/refs?service=git-upload-pack`, method: "GET", headers: {} }));
});

test("github_without_a_bound_token_is_retried_once_without_authorization", async () => {
  const seen = [];
  const realFetch = globalThis.fetch;
  globalThis.fetch = async (url, init) => {
    seen.push(init.headers.authorization);
    if (init.headers.authorization !== undefined) {
      throw new Error("PlaceholderMisuse: pidroid-secret:github-token is only allowed as the whole value of its bound header");
    }
    return new Response("ok", { status: 200 });
  };
  try {
    const http = m.fetchHttp(new AbortController().signal);
    const res = await http.request({ url: "https://github.com/o/r.git/info/refs", method: "GET", headers: {} });
    assert.equal(res.statusCode, 200);
    assert.deepEqual(seen, ["Basic pidroid-secret:github-token", undefined]);
    // Any other failure is not retried.
    seen.length = 0;
    globalThis.fetch = async (url, init) => {
      seen.push(init.headers.authorization);
      throw new Error("CapabilityDenied: no");
    };
    await assert.rejects(http.request({ url: "https://github.com/o/r.git/info/refs", method: "GET", headers: {} }), /CapabilityDenied/);
    assert.equal(seen.length, 1);
  } finally {
    globalThis.fetch = realFetch;
  }
});

/** A body as `_push` gives it: the lines before a pack, and what makes the pack. */
function packBody(size, log = []) {
  const make = async function* () {
    log.push("open");
    try {
      for (let at = 0; at < size; at += 500_000) yield new Uint8Array(Math.min(500_000, size - at)).fill(7);
      log.push("end");
    } finally {
      log.push("closed");
    }
  };
  return [new Uint8Array([1, 2]), make];
}
const read = async body => (body instanceof ReadableStream ? new Uint8Array(await new Response(body).arrayBuffer()) : body);

test("a_push_without_a_token_opens_the_pack_again", async () => {
  const realFetch = globalThis.fetch;
  try {
    for (const size of [10, 5_000_000]) {
      const log = [];
      const seen = [];
      globalThis.fetch = async (_url, init) => {
        if (init.headers.authorization !== undefined) {
          await init.body.cancel?.();
          throw new Error("PlaceholderMisuse: pidroid-secret:github-token is only allowed as the whole value of its bound header");
        }
        seen.push(init.duplex, await read(init.body));
        return new Response("ok", { status: 200 });
      };
      const http = m.fetchHttp(new AbortController().signal);
      await http.request({ url: "https://github.com/o/r.git/git-receive-pack", method: "POST", headers: {}, body: packBody(size, log) });
      assert.equal(seen[1].length, size + 2);
      assert.deepEqual([...seen[1].subarray(0, 3)], [1, 2, 7]);
      // A small one is sent whole, as git does it, and is at hand for the second try.
      assert.equal(seen[0], size === 10 ? undefined : "half");
      assert.deepEqual(log, size === 10 ? ["open", "end", "closed"] : ["open", "closed", "open", "end", "closed"]);
    }
  } finally {
    globalThis.fetch = realFetch;
  }
});

test("a_pack_that_cannot_be_made_or_sent", async () => {
  const realFetch = globalThis.fetch;
  try {
    const http = m.fetchHttp(new AbortController().signal);
    const request = body => http.request({ url: "http://x.test/r/git-receive-pack", method: "POST", headers: {}, body });
    const says = {
      "Network: request body timed out: the server takes no more of it": /The server stopped receiving/,
      "Network: response headers timed out": /The server stopped sending/,
      "Network: the server answered with a redirect (308), and a request body from a stream is sent only once": /has moved.*new address/,
    };
    for (const [message, text] of Object.entries(says)) {
      const log = [];
      globalThis.fetch = async (_url, init) => {
        await init.body.cancel?.();
        throw new Error(message);
      };
      await assert.rejects(request(packBody(3e6, log)), text);
      assert.deepEqual(log, ["open", "closed"]);
    }
    globalThis.fetch = async (_url, init) => new Response(await read(init.body));
    await assert.rejects(request([async function* () {
      yield new Uint8Array(2e6);
      throw new Error("an object is missing");
    }]), /an object is missing/);
  } finally {
    globalThis.fetch = realFetch;
  }
});

// What the agent is told about PiDroid's seeded source folder, which has a base tag and no remote-tracking refs: just
// before pushing a new branch, fetch the remote's HEAD from that tag, or the whole tree is uploaded.
test("a_new_branch_from_a_folder_with_no_tracking_refs_is_small_after_fetching_the_remotes_head", async () => {
  const big = await startGitServer({ repos: ["big"], seed: dir => fs.writeFileSync(path.join(dir, "big.bin"), randomBytes(200_000)) });
  try {
    const url = `${big.url}/big.git`;
    const http = m.fetchHttp(new AbortController().signal);
    const dir = path.join(tmp, "seeded");
    const author = { name: "T", email: "t@example.com" };
    await m.git.clone({ fs, http, dir, url, ref: "main", singleBranch: true, depth: 1 });
    fs.rmSync(path.join(dir, ".git", "refs", "remotes"), { recursive: true, force: true });
    await m.git.tag({ fs, dir, ref: "pidroid-base-test" });
    const pushed = async (name, fetchFirst) => {
      // The remote moves on after the folder was made, and after any earlier fetch.
      big.commit("big", "README.md", `${name}\n`);
      await m.git.branch({ fs, dir, ref: name, object: "pidroid-base-test", checkout: true });
      fs.writeFileSync(path.join(dir, `${name}.txt`), "one line\n");
      await m.git.add({ fs, dir, filepath: `${name}.txt` });
      await m.git.commit({ fs, dir, message: name, author });
      if (fetchFirst) {
        await m.git.fetch({ fs, http, dir, url, remote: "origin", ref: "pidroid-base-test", remoteRef: "HEAD", singleBranch: true });
      }
      const from = big.requests.length;
      await m.git.push({ fs, http, dir, url, ref: name });
      const post = big.requests.slice(from).find(r => r.method === "POST" && r.url.endsWith("/git-receive-pack"));
      return Number(post.headers["content-length"]);
    };
    assert.ok((await pushed("unfetched", false)) > 200_000);
    assert.ok((await pushed("fetched", true)) < 5_000);
    // An earlier fetch does not serve once the remote's main has moved.
    assert.ok((await pushed("stale", false)) > 200_000);
    assert.ok((await pushed("refetched", true)) < 5_000);
  } finally {
    await big.close();
  }
});
