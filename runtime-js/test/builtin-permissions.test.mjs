// What calls of the tickets, device and calendar tools ask permission for, as installed: the requests exactly as the
// gate sends them to Rust (the text, so key order counts), what the card says and the tools' traits. Cards and saved
// permissions are made from these.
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
const names = ["tickets", "device", "calendar"];
const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "builtin-permissions-")), "out.mjs");
await bundleNode({
  contents: [
    ...names.flatMap(n => [
      `export * as ${n} from "./src/builtins/${n}/index.ts";`,
      `export { default as ${n}Pkg } from "./src/builtins/${n}/package.json";`,
    ]),
    'export { declarationOf, toolTraits } from "./src/approvals.ts";',
    'export { installBuiltin } from "./src/core/install.ts";',
  ].join("\n"),
  out,
});
const m = await import(pathToFileURL(out).href);
for (const n of names) {
  const object = m[n].default ?? Object.values(m[n]).find(v => v?.name === n);
  m.installBuiltin({ install() {} }, n, m[`${n}Pkg`], object);
}

/** The requests of one call, as the text sent. */
async function asked(tool, args, cwd = "/workspace") {
  const d = m.declarationOf(tool);
  assert.equal(d.agentSays?.(args), undefined, `${tool} says nothing of its own`);
  return JSON.stringify(await d.declare(args, cwd, "7", { api: {}, context: {} }));
}

async function all(cases) {
  for (const [tool, args, expected, cwd] of cases) {
    assert.equal(await asked(tool, args, cwd), expected, `${tool} ${JSON.stringify(args)}`);
  }
}

test("tickets_ask_for_the_tickets_folder", async () => {
  const read = p => `{"verb":"read","path":"${p}"}`;
  const write = p => `{"verb":"write","path":"${p}"}`;
  const repo = "/fs/files/repo/.tickets";
  await all([
    ["ticket_list", { dir: "/files/repo" }, `[${read(repo)}]`],
    ["ticket_list", { dir: "repo///" }, `[${read(repo)}]`, "/files"],
    ["ticket_list", { dir: "/files/x/../repo", view: "ready" }, `[${read(repo)}]`],
    ["ticket_list", { dir: "" }, `[${read("/fs/workspace/.tickets")}]`],
    ["ticket_show", { dir: "@repo", id: "a" }, `[${read("/fs/files/@repo/.tickets")}]`, "/files"],
    ["ticket_write", { dir: "/shared/s/repo", action: "close", id: "a" }, `[${read("/fs/shared/s/repo/.tickets")},${write("/fs/shared/s/repo/.tickets")}]`],
    ["ticket_list", { dir: "/" }, "[]"],
    ["ticket_write", { dir: "/nowhere", action: "create" }, "[]"],
    ["ticket_show", { id: "a" }, "[]"],
    ["ticket_list", { dir: 3 }, "[]"],
  ]);
});

test("device_tools_ask_with_the_host_calls_arguments", async () => {
  const call = (p, args) => `[{"verb":"call","path":"/device/${p}","args":${args}}]`;
  await all([
    ["share", { path: "notes/a.txt" }, call("share", '{"op":"share","path":"/files/notes/a.txt"}'), "/files"],
    ["share", { text: "hi\n\ud800", title: "T" }, call("share", '{"op":"share","text":"hi\\n\\ud800","title":"T"}')],
    ["share", { text: "" }, call("share", '{"op":"share","text":""}')],
    ["share", { path: "/files/a", text: "x" }, "[]"],
    ["share", {}, "[]"],
    ["notify", { title: "Done", text: "x" }, call("notify", '{"conversationId":"7","op":"post","text":"x","title":"Done"}')],
    ["open_url", { url: "intent://x#Intent;end" }, call("open", '{"op":"open","url":"intent://x#Intent;end"}')],
    ["open_url", { url: "HTTPS://A.example" }, call("open", '{"op":"open","url":"HTTPS://A.example"}')],
    ["open_url", {}, "[]"],
  ]);
});

test("calendar_tools_ask_with_the_calls_arguments", async () => {
  const read = args => `[{"verb":"read","path":"/device/calendar","args":${args}}]`;
  await all([
    ["calendar_list", {}, read('{"op":"list"}')],
    ["calendar_list", { askUser: true }, read('{"askUser":true,"op":"list"}')],
    ["calendar_events", { to: "2027-01-08", from: "2027-01-07", calendars: ["2", "1"], limit: 5 }, read('{"calendars":["2","1"],"from":"2027-01-07","limit":5,"op":"events","to":"2027-01-08"}')],
    ["calendar_search", { query: "q" }, read('{"op":"search","query":"q"}')],
    ["calendar_event", { calendarId: "2", eventId: "3", begin: "2027-01-07T09:00:00Z" }, read('{"begin":"2027-01-07T09:00:00Z","calendarId":"2","eventId":"3","op":"event"}')],
  ]);
});

test("only_tickets_and_calendar_results_are_untrusted", () => {
  const untrusted = { untrustedContent: true };
  for (const t of ["ticket_list", "ticket_show", "ticket_write", "calendar_list", "calendar_events", "calendar_search", "calendar_event"]) {
    assert.deepEqual(m.toolTraits(t), untrusted, t);
  }
  for (const t of ["share", "notify", "open_url"]) assert.deepEqual(m.toolTraits(t), {}, t);
});
