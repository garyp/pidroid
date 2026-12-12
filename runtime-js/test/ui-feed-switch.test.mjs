// src/ui-feed.ts: feed switches are one queue (plan 1d Task 10, review): overlapping selections (a double tap, a route
// and a tap) run in call order, each stopping the previous watch before starting its own, so exactly one watch runs
// and it is the last one asked for. UI_FEED_SRC builds another ui-feed.ts (used to check the test fails on the old one).
import test from "node:test";
import assert from "node:assert/strict";
import { bundleNode } from "../build-plugin.mjs";
import { pathToFileURL } from "node:url";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { installFakeHost, useHost } from "./fake-host.mjs";

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "ui-feed-switch-"));
const out = path.join(dir, "ui-feed.mjs");
await bundleNode({
  entry: "src/ui-feed.ts",
  // The source's text stands in for src/ui-feed.ts, so its relative imports resolve as the real file's.
  ...(process.env.UI_FEED_SRC ? { contents: fs.readFileSync(process.env.UI_FEED_SRC, "utf8") } : {}),
  out,
});
installFakeHost();
const feedModule = await import(pathToFileURL(out).href);
const { startUiFeed, feedConversation } = feedModule;

const pushes = [];
useHost({
  ui_conversation: async json => {
    pushes.push(JSON.parse(json).conversationId);
    return ["{}", []];
  },
});

let running = 0;
const order = [];

/** A fake conversation whose `watch()` resolves after `gate` (if given). */
function conversation(id, gate) {
  return {
    id,
    async watch() {
      if (gate) await gate;
      running++;
      order.push(`start ${id}`);
      return {
        value: { entries: [], docs: {} },
        start() {},
        async stop() {
          running--;
          order.push(`stop ${id}`);
        },
      };
    },
  };
}

function deferred() {
  let resolve;
  const promise = new Promise(r => (resolve = r));
  return { promise, resolve };
}

test("overlapping_starts_leave_one_watch", async () => {
  const slow = deferred();
  const a = startUiFeed(conversation(1, slow.promise));
  const b = startUiFeed(conversation(2));
  // B's watch is ready long before A's.
  await new Promise(r => setTimeout(r, 20));
  slow.resolve();
  await Promise.all([a, b]);
  assert.equal(running, 1, `watches left running: ${running} (${order.join(", ")})`);
  assert.equal(feedConversation()?.id, 2);
  assert.deepEqual(order.slice(-3), ["start 1", "stop 1", "start 2"]);
  assert.equal(pushes.at(-1), "2");
});

test("switch_runs_in_call_order_and_survives_a_failed_pick", { skip: !feedModule.switchUiFeed }, async () => {
  const { switchUiFeed } = feedModule;
  const slow = deferred();
  const c = switchUiFeed(async () => {
    await slow.promise;
    return conversation(3);
  });
  const d = switchUiFeed(async () => conversation(4));
  const bad = switchUiFeed(async () => {
    throw new Error("NotFound: no conversation \"9\"");
  });
  slow.resolve();
  await c;
  await d;
  await assert.rejects(bad, /NotFound/);
  assert.equal(running, 1);
  assert.equal(feedConversation()?.id, 4);
});
