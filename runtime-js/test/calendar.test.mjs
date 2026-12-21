// Phase 6b Task 6 (design "The calendar extension: four read tools"; B25, B45, B47; P5, P29, P30): the `calendar`
// built-in's four read tools over `pidroid:device`'s `calendar` wrapper. The fake host serves `device_read` from the
// golden fixture (core/schema/tests/device/calendar/fixtures/mapped.json); a pi-durable Harness on `MemoryStorage` with
// pi-ai's faux provider runs real calls through the built-ins' hooks, installed in the order `boot` installs them
// (harness-adapter.ts, as untrusted.test.mjs does): `approvals`, `fit-images`, `image-budget`, the tools, code mode,
// `stamp` last.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { compile } from "@earendil-works/pi-schema";
import { formats } from "@earendil-works/pi-schema/formats";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";

// `src/host.ts` takes the host table as the bundle loads.
installFakeHost();
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-calendar-"));
const out = path.join(tmp, "calendar.mjs");
await bundleNode({
  agent: true,
  // pi-durable's tools and fit modules pull in Node built-ins the runtime never reaches: left to Node here.
  nodeExternal: true,
  // It bundles the codemode sandbox, which holds the prelude (the shipped agent bundle must not).
  unchecked: true,
  contents: [
    'export { Calendar } from "./src/builtins/calendar/index.ts";',
    'export { default as calendarPkg } from "./src/builtins/calendar/package.json";',
    'export { UNTRUSTED_FRAME, declarationOf, toolTraits } from "./src/approvals.ts";',
    'export { bind as bindDevice } from "./src/pidroid/device.ts";',
    'export { Approvals } from "./src/builtins/approvals/index.ts";',
    'export { Stamp } from "./src/builtins/stamp/index.ts";',
    'export { installBuiltin } from "./src/builtins/install.ts";',
    'export { createImageBudget } from "./src/image-budget.ts";',
    'export { Codemode } from "./src/builtins/codemode/index.ts";',
    'export { Harness, MemoryStorage, ToolResultEntry, ToolTask, createRegistry, defineExtension, hook } from "@earendil-works/pi-durable";',
    'export { createFitImagesExtension } from "@earendil-works/pi-durable/images/fit";',
    'export { createCodemodeExtension } from "@earendil-works/pi-durable/codemode";',
    'export { InlineCodemodeSandbox } from "@earendil-works/pi-codemode";',
    'export { createModels } from "@earendil-works/pi-ai/models";',
    'export { fauxAssistantMessage, fauxProvider, fauxToolCall } from "@earendil-works/pi-ai/providers/faux";',
    'export { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";',
  ].join("\n"),
  out,
});
const m = await import(pathToFileURL(out).href);
fs.rmSync(tmp, { recursive: true, force: true });

const ctx = m.BACKGROUND_CONTEXT;
/** The wrappers' builders and schemas, shared by every binding. */
const calendar = m.bindDevice("calendar").calendar;
const text = t => ({ type: "text", text: t });
const countFrames = output =>
  output.filter(b => b.type === "text" && b.text.includes("is external content from outside PiDroid")).length;

/** The golden fixture's Events and Calendars. */
const mapped = JSON.parse(
  fs.readFileSync(new URL("../../core/schema/tests/device/calendar/fixtures/mapped.json", import.meta.url), "utf8"),
);
const EVENTS = Object.values(mapped).filter(v => v["@type"] === "Event");
const CALENDARS = Object.values(mapped).filter(v => v["@type"] !== "Event");

const FROM = "2027-01-04";
const TO = "2027-01-10";

/** Each tool, sample arguments and the fixture value its op answers. */
const SAMPLES = {
  calendar_list: { op: "list", args: { askUser: true }, value: { calendars: CALENDARS, notAllowed: 2, truncated: false, notes: [] } },
  calendar_events: {
    op: "events",
    args: { from: FROM, to: TO, calendars: ["2"], limit: 20 },
    value: { events: EVENTS, truncated: true, notes: [{ kind: "invalid", count: 1 }] },
  },
  calendar_search: {
    op: "search",
    args: { query: "standup", from: FROM, to: TO },
    value: { events: EVENTS.slice(0, 2), truncated: false, notes: [] },
  },
  calendar_event: {
    op: "event",
    args: { calendarId: "2", eventId: "7", begin: "2027-01-05T09:00:00Z" },
    value: { event: mapped.performer_attendee },
  },
};

/** The `calendar` built-in's tool `name` (as registered, before `installBuiltin` stamps it). */
function tool(name) {
  const found = m.Calendar.tools.find(t => t.name === name);
  assert.ok(found, name);
  return found;
}

/**
 * Answers `device_read` with `answer(args)` (a value, or a thrown host error), recording each call's arguments, and
 * lets the gate allow every call.
 */
function calendarHost(answer) {
  const reads = [];
  useHost({
    broker_check: async () => [JSON.stringify({ verdict: "allow", lease: "lease-1" }), []],
    broker_task_ended: async () => ["{}", []],
    device_read: async json => {
      const args = JSON.parse(json);
      reads.push(args);
      return [JSON.stringify(await answer(args)), []];
    },
  });
  return reads;
}

/**
 * `calendarHost` plus the zone host calls, for a phone in America/New_York: `time_local` follows the US DST rules of
 * 2027 (the clocks jump from 02:00 EST to 03:00 EDT on 2027-03-14 at 07:00Z); `time_now` is that Sunday.
 */
function zoneHost(answer) {
  const SPRING = Date.parse("2027-03-14T07:00:00Z");
  const reads = calendarHost(answer);
  useHost({
    broker_check: async () => [JSON.stringify({ verdict: "allow", lease: "lease-1" }), []],
    broker_task_ended: async () => ["{}", []],
    device_read: async json => {
      const args = JSON.parse(json);
      reads.push(args);
      return [JSON.stringify(await answer(args)), []];
    },
    time_now: async () => [
      JSON.stringify({ ms: SPRING - 3_600_000, local: "2027-03-14T01:00", date: "2027-03-14", weekday: "Sunday", zone: "America/New_York", offset: "-05:00" }),
      [],
    ],
    time_local: async json => {
      const { ms } = JSON.parse(json);
      const offset = ms < SPRING ? -5 : -4;
      const local = new Date(ms + offset * 3_600_000).toISOString().slice(0, 16);
      return [JSON.stringify({ ms, local, zone: "America/New_York", offset: offset === -5 ? "-05:00" : "-04:00" }), []];
    },
  });
  return reads;
}

/** A host answering each op with its sample value. */
const sampleHost = () => calendarHost(({ args }) => Object.values(SAMPLES).find(s => s.op === args.op).value);

/** pi-codemode's inline sandbox on the QuickJS build its package uses. */
const quickjs = await WebAssembly.compile(fs.readFileSync("node_modules/quickjs-wasi/quickjs.wasm"));
/** An image processor that keeps every image as it is (the `fit-images` hook still runs). */
const keepImages = { prepare: async (bytes, mimeType) => ({ data: Buffer.from(bytes).toString("base64"), mimeType }) };

/**
 * Runs one model turn that calls `calls` (`[name, args]`) with the built-ins installed as `boot` installs them (the
 * `calendar` built-in with its real package.json, code mode when `codemode`), then a final answer. Returns each call's
 * model-facing content from the transcript and every result the hooks settled (a spy after `stamp`).
 */
async function turn(calls, { codemode = false } = {}) {
  const sections = [];
  const faux = m.fauxProvider({ provider: "faux", models: [{ id: "m" }] });
  const models = m.createModels();
  models.setProvider(faux.provider);
  faux.setResponses([
    context => {
      sections.push(...context.messages.filter(msg => msg.role === "system").map(msg => msg.sections?.calendar).filter(Boolean));
      return m.fauxAssistantMessage(
        calls.map(([name, args], i) => m.fauxToolCall(name, args, { id: `call_${i}` })),
        { stopReason: "toolUse" },
      );
    },
    m.fauxAssistantMessage("done"),
  ]);
  const registry = m.createRegistry();
  m.installBuiltin(registry, "approvals", { version: "1.0.0" }, m.Approvals);
  registry.install(m.createFitImagesExtension(keepImages));
  registry.install(m.createImageBudget(async () => undefined));
  if (codemode) {
    registry.install(m.createCodemodeExtension({ sandbox: new m.InlineCodemodeSandbox({ wasm: quickjs }), models: false }));
  }
  m.installBuiltin(registry, "calendar", m.calendarPkg, m.Calendar);
  registry.install(m.Stamp);
  const settled = [];
  registry.install(
    m.defineExtension({
      name: "spy",
      hooks: [m.hook(m.ToolTask, { afterTool: (call, result) => void settled.push({ call, result }) })],
    }),
  );
  const harness = await m.Harness.open(new m.MemoryStorage(), { models, registry }, ctx);
  try {
    const conversation = await harness.createConversation(
      { ownership: { kind: "ownerless" }, agent: { model: { provider: "faux", modelId: "m" } } },
      ctx,
    );
    const submission = await conversation.submit({ type: "input", content: "go" }, ctx);
    const done = await submission.wait(ctx);
    assert.equal(done.status, "done", JSON.stringify(done));
    const results = new Map();
    let cursor;
    do {
      const page = await conversation.entries({ order: "ascending" }, 100, cursor, ctx);
      for (const e of page.items) {
        if (!m.ToolResultEntry.is(e)) continue;
        for (const msg of e.model ?? []) if (msg.role === "toolResult") results.set(msg.toolName, msg);
      }
      cursor = page.next;
    } while (cursor);
    return { results, settled, sections };
  } finally {
    await harness.close(ctx);
  }
}

/** The settled result of the call of `name` (the model's, unless `nested`). */
function settledOf(settled, name, nested = false) {
  const found = settled.find(s => s.call.name === name && (s.call.parent !== undefined) === nested);
  assert.ok(found, `${name} settled`);
  return found.result;
}

test("four tools with schemas", () => {
  assert.equal(m.Calendar.name, "calendar");
  assert.deepEqual(m.Calendar.namespace, { name: "calendar", description: "Read the phone's calendars the user allowed" });
  assert.deepEqual(
    m.Calendar.tools.map(t => t.name),
    ["calendar_list", "calendar_events", "calendar_search", "calendar_event"],
  );
  for (const [name, { op }] of Object.entries(SAMPLES)) {
    const t = tool(name);
    assert.equal(t.replay, "safe", name);
    assert.equal(t.outputLimits.maxBytes, 65536, name);
    assert.equal(t.outputLimits.retain ?? "head", "head", name);
    assert.equal(t.callers, undefined, `${name}: default callers`);
    assert.equal(t.structuredOutputSchema, calendar[op].toolSchema, name);
    assert.deepEqual(m.toolTraits(name), { untrustedContent: true }, name);
  }
  // The descriptions: how errors come, and the series' rules on an occurrence (P16).
  for (const t of m.Calendar.tools) {
    assert.match(t.description, /JSCalendar \(RFC 8984\)/, t.name);
    assert.match(t.description, /permission_off means ask the user to turn on Calendar/, t.name);
    assert.match(t.description, /"CapabilityDenied: Denied by the user: …"/, t.name);
  }
  assert.match(tool("calendar_events").description, /pidroid\.app:seriesRecurrenceRules/);
  assert.match(tool("calendar_list").description, /askUser: true/);
  // The tool views (H6: icon `event`).
  const views = m.calendarPkg.pidroid.toolViews;
  assert.deepEqual(views, {
    calendar_list: { displayName: "Calendars", icon: "event", summary: "{details.count} calendars" },
    calendar_events: { displayName: "Calendar", icon: "event", summary: "{args.from} – {args.to}" },
    calendar_search: { displayName: "Search calendar", icon: "event", summary: "{args.query}" },
    calendar_event: { displayName: "Event", icon: "event", summary: "{args.begin}" },
  });
});

test("parameters", () => {
  const p = name => tool(name).parameters;
  assert.deepEqual(Object.keys(p("calendar_list").properties), ["askUser"]);
  assert.deepEqual(p("calendar_list").required ?? [], []);
  assert.deepEqual(Object.keys(p("calendar_events").properties), ["from", "to", "calendars", "limit"]);
  assert.deepEqual(p("calendar_events").required, ["from", "to"]);
  assert.deepEqual(Object.keys(p("calendar_search").properties), ["query", "from", "to", "calendars", "limit"]);
  assert.deepEqual(p("calendar_search").required, ["query"]);
  assert.deepEqual(Object.keys(p("calendar_event").properties), ["calendarId", "eventId", "begin"]);
  assert.deepEqual(p("calendar_event").required, ["calendarId", "eventId", "begin"]);
  // The declaration's caps (core/schema/device-sources.json), so the model sees them.
  assert.equal(p("calendar_events").properties.calendars.maxItems, 50);
  assert.equal(p("calendar_events").properties.limit.minimum, 1);
  assert.equal(p("calendar_events").properties.limit.maximum, 200);
  assert.equal(p("calendar_search").properties.query.minLength, 1);
  assert.equal(p("calendar_search").properties.query.maxLength, 200);
});

test("declares the request", () => {
  for (const [name, { op, args }] of Object.entries(SAMPLES)) {
    const declare = m.declarationOf(name).declare;
    assert.deepEqual(declare(args, "/workspace", "1"), [calendar[op].request(args)], name);
    assert.deepEqual(declare(args, "/workspace", "1")[0].path, "/device/calendar");
  }
  assert.deepEqual(m.declarationOf("calendar_list").declare({}, "/workspace", "1"), [
    { verb: "read", path: "/device/calendar", args: { op: "list" } },
  ]);
});

/** The model's text of `value` whose list is at top-level `key`: each entry on its own line, that key last. */
function listText(value, key) {
  const { [key]: list, ...rest } = value;
  const others = Object.entries(rest).map(([k, v]) => `${JSON.stringify(k)}:${JSON.stringify(v)}`);
  const entries = list.length === 0 ? "[]" : `[\n${list.map(e => JSON.stringify(e)).join(",\n")}\n]`;
  return `{${[...others, `${JSON.stringify(key)}:${entries}`].join(",")}}`;
}

test("list ops carry their list pointer", () => {
  assert.equal(calendar.list.listPointer, "/calendars");
  assert.equal(calendar.events.listPointer, "/events");
  assert.equal(calendar.search.listPointer, "/events");
  assert.equal(calendar.event.listPointer, undefined);
  assert.equal(m.bindDevice("other").share.listPointer, undefined);
});

test("output is the JSON of structuredOutput", async () => {
  const reads = sampleHost();
  const { settled } = await turn(Object.entries(SAMPLES).map(([name, { args }]) => [name, args]));
  for (const [name, { args, value }] of Object.entries(SAMPLES)) {
    const result = settledOf(settled, name);
    assert.notEqual(result.isError, true, name);
    assert.deepEqual(result.structuredOutput, value, name);
    // The frame, then the value's JSON: a list op's one entry a line, its other fields first (Task 6 ruling 1).
    assert.equal(result.output.length, 2, name);
    assert.equal(result.output[1].type, "text", name);
    const said = result.output[1].text;
    assert.deepEqual(JSON.parse(said), value, name);
    const key = { calendar_list: "calendars", calendar_event: undefined }[name] ?? "events";
    assert.equal(said, name === "calendar_event" ? JSON.stringify(value, null, 1) : listText(value, key), name);
    if (name !== "calendar_event") {
      const entries = value[key];
      assert.equal(said.split("\n").length, entries.length + 2, `${name}: a line per entry`);
    }
    const { _pidroid, ...details } = result.details;
    assert.deepEqual(_pidroid, { ext: "calendar", ver: "1.0.0" });
    const count = value.calendars?.length ?? value.events?.length ?? 1;
    assert.deepEqual(details, { count, truncated: value.truncated ?? false }, name);
    // Each op read exactly its arguments, under the built-in's name.
    const read = reads.find(r => r.args.op === SAMPLES[name].op);
    assert.equal(read.ext, "calendar");
    assert.deepEqual(read.args, calendar[SAMPLES[name].op].request(args).args, name);
    // Durable checked the value against the tool schema; check it again as Durable compiles it (H19).
    assert.ok(compile(tool(name).structuredOutputSchema, { formats, unresolvedRefs: "reject" }).check(value), name);
  }
  useHost({});
});

test("framed once for the model, clean for scripts", async () => {
  sampleHost();
  const { args, value } = SAMPLES.calendar_events;
  const model = await turn([["calendar_events", args]]);
  const content = model.results.get("calendar_events").content;
  assert.deepEqual(content[0], text(m.UNTRUSTED_FRAME("calendar_events")));
  assert.equal(countFrames(content), 1);
  assert.deepEqual(content.slice(1), [text(listText(value, "events"))]);

  const script =
    `const r = await tools.calendar_events(${JSON.stringify(args)});` +
    "console.log(JSON.stringify({ n: r.events.length, first: r.events[0].id, truncated: r.truncated }));";
  const { results, settled } = await turn([["codemode", { code: script }]], { codemode: true });
  // The script's nested call got the clean value: no frame on its result.
  const nested = settledOf(settled, "calendar_events", true);
  assert.equal(countFrames(nested.output), 0);
  assert.deepEqual(nested.structuredOutput, value);
  // The code mode result reaches the model framed exactly once, first.
  const cm = results.get("codemode").content;
  assert.deepEqual(cm[0], text(m.UNTRUSTED_FRAME("codemode")));
  assert.equal(countFrames(cm), 1);
  const said = JSON.stringify({ n: value.events.length, first: value.events[0].id, truncated: true });
  assert.ok(cm.some(b => (b.text ?? "").includes(said)), JSON.stringify(cm));
  useHost({});
});

test("error is data", async () => {
  const off = { code: "permission_off", source: "/device/calendar", permission: "android.permission.READ_CALENDAR" };
  calendarHost(() => {
    throw new Error(`DeviceError ${JSON.stringify(off)}`);
  });
  const { results, settled } = await turn([["calendar_events", SAMPLES.calendar_events.args]]);
  const result = settledOf(settled, "calendar_events");
  assert.equal(result.isError, true);
  assert.deepEqual(result.structuredOutput, { error: off });
  assert.deepEqual(result.output.slice(1), [text(JSON.stringify({ error: off }, null, 1))]);
  assert.deepEqual(Object.keys(result.details), ["_pidroid"], "no count on an error");
  const content = results.get("calendar_events");
  assert.equal(content.isError, true);
  assert.deepEqual(content.content, [text(m.UNTRUSTED_FRAME("calendar_events")), text(JSON.stringify({ error: off }, null, 1))]);
  // Any other host failure is not data: Durable reports the throw.
  calendarHost(() => {
    throw new Error("BadHandle: unknown host function device_read");
  });
  const broken = settledOf((await turn([["calendar_list", {}]])).settled, "calendar_list");
  assert.equal(broken.isError, true);
  assert.equal(broken.structuredOutput, undefined);
  useHost({});
});

test("huge_result_framed_and_cut", async () => {
  // Review Focus 4: 300 events with 20 000-character descriptions, about 6 MB of JSON.
  const base = mapped.timed_berlin;
  const events = Array.from({ length: 300 }, (_, i) => ({
    ...base,
    id: `${1000 + i}`,
    uid: `huge-${i}@pidroid.test`,
    description: `${i} `.padEnd(20000, "x"),
  }));
  const value = { events, truncated: true, notes: [] };
  assert.ok(JSON.stringify(value).length > 6_000_000);
  calendarHost(() => value);
  const { args } = SAMPLES.calendar_events;
  const { results, settled } = await turn([["calendar_events", args]]);
  const content = results.get("calendar_events").content;
  const all = content.map(b => b.text ?? "").join("");
  assert.ok(all.startsWith(m.UNTRUSTED_FRAME("calendar_events")), all.slice(0, 200));
  assert.equal(countFrames(content), 1);
  assert.ok(Buffer.byteLength(content[0].text) <= 65536, `${Buffer.byteLength(content[0].text)} bytes kept`);
  // The frame, the fields beside the list, then whole entries only (each line parses), then Durable's note.
  const kept = content[0].text.slice(m.UNTRUSTED_FRAME("calendar_events").length);
  assert.ok(kept.startsWith('{"truncated":true,"notes":[],"events":[\n'), kept.slice(0, 200));
  const lines = kept.split("\n").slice(1).filter(l => l !== "");
  assert.ok(lines.length >= 1, "at least the first whole entry");
  lines.forEach((l, i) => assert.deepEqual(JSON.parse(l.replace(/,$/, "")), events[i], `entry ${i}`));
  assert.ok(lines.length < 300);
  assert.match(all, /Output truncated/);
  assert.ok(Buffer.byteLength(all) < 66 * 1024, `${Buffer.byteLength(all)} bytes for the model`);
  // Programs get it whole.
  const result = settledOf(settled, "calendar_events");
  assert.equal(result.structuredOutput.events.length, 300);
  assert.equal(result.details.count, 300);
  assert.equal(result.details.truncated, true);

  // A code mode script gets every entry.
  const script =
    `const r = await tools.calendar_events(${JSON.stringify(args)});` +
    "console.log(`got ${r.events.length} events, ${r.events.reduce((n, e) => n + e.description.length, 0)} characters`);";
  const cm = await turn([["codemode", { code: script }]], { codemode: true });
  const said = cm.results.get("codemode").content.map(b => b.text ?? "").join("");
  assert.match(said, /got 300 events, 6000000 characters/);
  useHost({});
});

test("huge_event_keeps_whole_lines_of_content", async () => {
  // Final review I2: one event with 600 participants is over Durable's 64 KiB cut as one line; as lines, the model keeps
  // whole lines of content after the frame, not only the frame.
  const participants = Object.fromEntries(
    Array.from({ length: 600 }, (_, i) => [
      `p${i}`,
      {
        "@type": "Participant",
        name: `Guest ${i} ${"n".repeat(60)}`,
        email: `guest${i}@example.com`,
        roles: { attendee: true },
        participationStatus: "needs-action",
      },
    ]),
  );
  const value = { event: { ...mapped.timed_berlin, participants } };
  assert.ok(JSON.stringify(value).length > 65536);
  calendarHost(() => value);
  const { results, settled } = await turn([["calendar_event", SAMPLES.calendar_event.args]]);
  const content = results.get("calendar_event").content;
  const frame = m.UNTRUSTED_FRAME("calendar_event");
  assert.equal(countFrames(content), 1);
  assert.ok(Buffer.byteLength(content[0].text) <= 65536, `${Buffer.byteLength(content[0].text)} bytes kept`);
  const kept = content[0].text.slice(frame.length);
  assert.ok(kept.length > 1000, `only ${kept.length} characters after the frame`);
  assert.match(kept, /"title": /);
  assert.match(kept, /"utcStart": /);
  assert.match(kept, /"guest0@example.com"/);
  assert.match(kept, /"p1": \{/);
  assert.doesNotMatch(kept, /"guest599@example.com"/);
  assert.match(content.map(b => b.text ?? "").join(""), /Output truncated/);
  // Programs get it whole, and the full text parses back to the value.
  assert.deepEqual(settledOf(settled, "calendar_event").structuredOutput, value);
  useHost({});
});

test("uncut multi-line output parses back to the value", async () => {
  // The device helper's text for a list op, with and without the pointer; JSON.parse gives the value back.
  const value = { events: EVENTS, truncated: false, notes: [{ kind: "hidden", items: ["3"] }] };
  calendarHost(() => value);
  const { settled } = await turn([["calendar_events", SAMPLES.calendar_events.args]]);
  const said = settledOf(settled, "calendar_events").output[1].text;
  assert.ok(said.includes("\n"));
  assert.deepEqual(JSON.parse(said), value);
  // An empty list stays on one line.
  calendarHost(() => ({ events: [], truncated: false, notes: [] }));
  const empty = settledOf((await turn([["calendar_events", SAMPLES.calendar_events.args]])).settled, "calendar_events");
  assert.equal(empty.output[1].text, '{"truncated":false,"notes":[],"events":[]}');
  useHost({});
});

test("timed events carry their start in the phone's zone, across a DST change", async () => {
  const at = (id, utcStart, extra = {}) => ({ "@type": "Event", id, uid: `u${id}`, start: "2027-03-14T00:00:00", duration: "PT1H", utcStart, ...extra });
  const value = {
    events: [
      at("1", "2027-03-14T06:30:00Z"),
      at("2", "2027-03-14T07:30:00Z"),
      at("3", "2027-03-14T00:00:00Z", { showWithoutTime: true }),
    ],
    truncated: false,
    notes: [],
  };
  zoneHost(() => value);
  for (const name of ["calendar_events", "calendar_search"]) {
    const args = name === "calendar_events" ? { from: "2027-03-14T01:30", to: "2027-03-14T03:30" } : { query: "x" };
    const { settled } = await turn([[name, args]]);
    const got = settledOf(settled, name).structuredOutput;
    // 06:30Z is 01:30 EST; an hour later the clocks have jumped, and 07:30Z is 03:30 EDT.
    assert.deepEqual(
      got.events.map(e => e["pidroid.app:localStart"]),
      ["2027-03-14T01:30-05:00", "2027-03-14T03:30-04:00", undefined],
      name,
    );
    assert.equal(got["pidroid.app:phoneTimeZone"], "America/New_York");
    assert.ok(compile(tool(name).structuredOutputSchema, { formats, unresolvedRefs: "reject" }).check(got), name);
  }
  useHost({});
});

test("the section names the zone and the date; a local date-time is a documented form", async () => {
  zoneHost(() => ({ events: [], truncated: false, notes: [] }));
  const { sections } = await turn([["calendar_list", {}]]);
  assert.equal(sections.length, 1, JSON.stringify(sections));
  assert.match(sections[0], /The phone's time zone is America\/New_York\. Today is Sunday, 2027-03-14\./);
  for (const name of ["calendar_events", "calendar_search"]) {
    const { from } = tool(name).parameters.properties;
    assert.match(from.description ?? from.anyOf?.[0]?.description ?? JSON.stringify(from), /date-time in the phone's time zone \(2027-01-04T09:00\)/, name);
  }
  useHost({});
});

test("the section still renders when the host cannot answer time_now", async () => {
  // `calendarHost` has no `time_now`: the host call fails.
  calendarHost(() => ({ events: [], truncated: false, notes: [] }));
  const { sections } = await turn([["calendar_list", {}]]);
  assert.deepEqual(sections, ["<calendar>\nCalendar times without an offset are in the phone's time zone.\n</calendar>"]);
  useHost({});
});
