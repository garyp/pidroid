// The smoke suite: what PiDroid runs on a candidate build of its own JavaScript before the
// user is asked to approve it. Rust boots the candidate bundle in a sandbox runtime child (no network, no data
// directory, no secrets, no host functions) and calls `runSmoke`, which exercises the bundle's own code:
//
//   boot          a pi-durable Harness opens over MemoryStorage with pi-ai's faux provider, and a conversation starts
//   turn          the faux model answers one text turn
//   tool_call     the faux model calls a built-in tool (fs-tools `write`) and gets its result
//   a2ui_render   a `render_ui` document compiles to A2UI messages that the renderer-side `validatePayload` accepts
//   tool_views    every built-in's tool-view components pass `validatePayload` against the catalog (the views come from
//                 Rust, which reads each built-in's package.json: `input.toolViews`)
//   builtin_names every built-in's extension is named as its directory (`describeDerived` throws otherwise)
//   host_<group>  one cheap call per host-function group through the bundle's own `hostCall`, answered by a recording
//                 host (`recordingHost`); the groups come from Rust (`input.hostGroups`)
//
// pi-ai's `providers/faux` is a module of the bundle anyway (the extension tests use it), so this adds no test hook to a
// release build. The recording host is installed over `host.ts`'s table for the run (`swapHost`) and removed after.
// `runBuiltinTool` runs one built-in's tool through the same faux turn: Rust uses it to show that a tool a candidate
// added is callable.
import { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";
import { createModels } from "@earendil-works/pi-ai/models";
import { fauxAssistantMessage, fauxProvider, fauxText, fauxToolCall } from "@earendil-works/pi-ai/providers/faux";
import { Harness, MemoryStorage, ToolResultEntry, createRegistry, type Extension } from "@earendil-works/pi-durable";
import { validatePayload } from "@a2ui/agent";
import { Approvals } from "./core/approvals/index.ts";
import { FsTools } from "./builtins/fs-tools/index.ts";
import { installBuiltin } from "./core/install.ts";
import type { PiDroidExtension } from "./pidroid/extension.ts";
import { compileUi, runtimeCatalog } from "./core/a2ui/compile.ts";
import { BUILTINS, describeDerived } from "./derived.ts";
import { hostCall, swapHost, type HostTable } from "./host.ts";
import { toolViewProblems } from "./tool-views-check.js";

/** One smoke step's outcome, as Rust reads it. */
export type SmokeStep = { name: string; ok: boolean; detail: string };

/** What Rust tells the suite: the tool views it read from the tree, and the host-function groups to probe. */
export type SmokeInput = {
  toolViews?: Record<string, Record<string, unknown>>;
  hostGroups?: string[];
};

/** Longest one step may take (the sandbox's wall is the whole run's). */
const STEP_MS = 10_000;
const DETAIL_CHARS = 300;
const ctx = BACKGROUND_CONTEXT;

/** A host function: `(json, bufs) => Promise<[json, bufs]>`, as Rust installs them (host.ts). */
type HostFn = HostTable[string];

/**
 * One cheap, harmless call per host-function group, and the answer the recording host gives it. Rust names the groups
 * (`input.hostGroups`, `core/pidroid-core/src/jsbuild/candidate.rs` `HOST_GROUPS`: the prefixes of the host table's
 * names); a group Rust names that has no probe here fails its step, so a new group cannot go unchecked.
 */
const PROBES: Record<string, { fn: string; args: unknown; reply: unknown; buf?: boolean }> = {
  broker: { fn: "broker_check", args: { requests: [] }, reply: { verdict: "allow", lease: "smoke-lease" } },
  codemode: { fn: "codemode_stop", args: { id: "smoke" }, reply: {} },
  device: { fn: "device_read", args: { op: "list" }, reply: { calendars: [] } },
  diag: { fn: "diag_report", args: { kind: "smoke" }, reply: {} },
  ext: { fn: "ext_faulted", args: { name: "smoke" }, reply: {} },
  fetch: { fn: "fetch_abort", args: { id: "smoke" }, reply: {} },
  git: { fn: "git_progress", args: { id: "smoke" }, reply: { ok: true, value: null } },
  html: { fn: "html_text", args: { html: "<p>hi</p>" }, reply: { text: "hi", cut: false } },
  image: { fn: "image_prepare", args: { mimeType: "image/png" }, reply: { mimeType: "image/png" } },
  mcp: { fn: "mcp_status", args: {}, reply: { servers: [] } },
  redact: { fn: "redact_text", args: { text: "smoke" }, reply: { text: "smoke" } },
  run: { fn: "run_failed", args: { reason: "smoke" }, reply: {} },
  skills: { fn: "skills_check", args: { names: [] }, reply: { ok: true } },
  source: { fn: "source_propose", args: { description: "smoke" }, reply: { digest: "smoke" } },
  sql: { fn: "sql_exec", args: { sql: "select 1" }, reply: { changes: 0 } },
  surface: { fn: "surface_update", args: { surfaceId: "smoke" }, reply: { updated: 0 } },
  time: {
    fn: "time_now",
    args: {},
    reply: { ms: 0, local: "1970-01-01T00:00", date: "1970-01-01", weekday: "Thursday", zone: "UTC", offset: "+00:00" },
  },
  ui: { fn: "ui_conversations", args: {}, reply: { items: [] } },
  user: { fn: "user_instructions_get", args: {}, reply: { text: "" } },
  vfs: { fn: "vfs_reader_read", args: { id: "smoke", offset: 0, length: 3 }, reply: { data: { $buf: 0 } }, buf: true },
  wake: { fn: "wake_changed", args: {}, reply: {} },
};

/** What each host function the suite's turns reach answers, besides the probes. */
const EXTRA_REPLIES: Record<string, unknown> = {
  broker_check: { verdict: "allow", lease: "smoke-lease" },
  broker_task_ended: {},
  broker_abort: {},
};

/**
 * A host that answers every function of the probes and the gate with its canned reply, recording each call. Nothing in
 * it reaches the outside: it is the sandbox's whole host.
 */
export function recordingHost(): { table: HostTable; calls: { name: string; json: string }[] } {
  const calls: { name: string; json: string }[] = [];
  const table: HostTable = Object.create(null);
  const answer = (name: string, reply: unknown, buf: boolean): HostFn =>
    async json => {
      calls.push({ name, json });
      return [JSON.stringify(reply), buf ? [new Uint8Array([1, 2, 3])] : []];
    };
  for (const [name, reply] of Object.entries(EXTRA_REPLIES)) table[name] = answer(name, reply, false);
  for (const p of Object.values(PROBES)) table[p.fn] = answer(p.fn, p.reply, p.buf === true);
  return { table, calls };
}

function errorText(e: unknown): string {
  if (e instanceof Error) return e.name === "Error" ? e.message : `${e.name}: ${e.message}`;
  return String(e);
}

/** `s` cut to `DETAIL_CHARS`, never inside a surrogate pair. */
function cut(s: string): string {
  const t = s.slice(0, DETAIL_CHARS);
  return /[\uD800-\uDBFF]$/.test(t) && s.length > DETAIL_CHARS ? t.slice(0, -1) : t;
}

/** `fn()` raced against `ms`. */
async function within<T>(ms: number, what: string, fn: () => Promise<T>): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new Error(`${what} did not finish within ${ms} ms`)), ms);
  });
  try {
    return await Promise.race([fn(), timeout]);
  } finally {
    clearTimeout(timer);
  }
}

async function step(name: string, fn: () => Promise<string | void>): Promise<SmokeStep> {
  try {
    const detail = await within(STEP_MS, name, fn);
    return { name, ok: true, detail: cut(detail ?? "") };
  } catch (e) {
    return { name, ok: false, detail: cut(errorText(e)) };
  }
}

/**
 * The environment fs-tools' `write` needs, in memory: path resolution and `writeFile`. Everything else an environment
 * has is absent, so a tool that needs more fails loudly rather than silently reaching a disk the sandbox does not have.
 */
function memoryEnv(files: Map<string, string>): never {
  const ok = <T>(value: T) => Promise.resolve({ ok: true as const, value });
  const env = {
    id: "smoke-memory",
    cwd: "/",
    absolutePath: (p: string) => ok(p.startsWith("/") ? p : `/${p}`),
    joinPath: (parts: string[]) => ok(parts.join("/").replace(/\/+/g, "/")),
    canonicalPath: (p: string) => ok(p),
    writeFile: (p: string, content: string | Uint8Array) => {
      files.set(p, typeof content === "string" ? content : new TextDecoder().decode(content));
      return ok(undefined);
    },
  };
  return env as never;
}

type Turn = { status: string; texts: string[]; results: { name: string; isError: boolean; text: string }[] };

/**
 * One faux conversation: `extensions` installed as `boot` installs built-ins (the approval gate first), the faux model
 * answering `responses` in order, one user input; what the transcript holds after it settles.
 */
async function fauxTurn(
  extensions: [string, Extension | PiDroidExtension][],
  responses: ReturnType<typeof fauxAssistantMessage>[],
  env?: never,
): Promise<Turn> {
  const faux = fauxProvider({ provider: "faux", models: [{ id: "m" }] });
  const models = createModels();
  models.setProvider(faux.provider);
  faux.setResponses(responses);
  const registry = createRegistry();
  installBuiltin(registry, "approvals", { version: "1.0.0" }, Approvals);
  for (const [name, ext] of extensions) installBuiltin(registry, name, { version: "1.0.0" }, ext);
  const harness = await Harness.open(new MemoryStorage(), { models, registry, ...(env === undefined ? {} : { env: () => env }) }, ctx);
  try {
    const conversation = await harness.createConversation(
      { ownership: { kind: "ownerless" }, agent: { model: { provider: "faux", modelId: "m" } } },
      ctx,
    );
    const submission = await conversation.submit({ type: "input", content: "go" }, ctx);
    const done = await submission.wait(ctx);
    const texts: string[] = [];
    const results: Turn["results"] = [];
    let cursor: Parameters<typeof conversation.entries>[2];
    do {
      const page = await conversation.entries({ order: "ascending" }, 100, cursor, ctx);
      for (const e of page.items) {
        for (const msg of (e as { model?: unknown[] }).model ?? []) {
          const m = msg as { role?: string; content?: unknown; toolName?: string; isError?: boolean };
          const text = Array.isArray(m.content)
            ? m.content.map(c => ((c as { type?: string; text?: string }).type === "text" ? (c as { text: string }).text : "")).join("")
            : typeof m.content === "string"
              ? m.content
              : "";
          if (m.role === "assistant") texts.push(text);
          else if (m.role === "toolResult" && ToolResultEntry.is(e)) {
            results.push({ name: String(m.toolName), isError: m.isError === true, text });
          }
        }
      }
      cursor = page.next;
    } while (cursor);
    return { status: String((done as { status: string }).status), texts, results };
  } finally {
    await harness.close(ctx);
  }
}

/** The built-in extension named `name`, as the build registers it (`describeDerived`'s own table). */
function builtin(name: string): Extension | PiDroidExtension {
  const ext = BUILTINS[name];
  if (ext === undefined) throw new Error(`there is no built-in named ${name}`);
  return ext as Extension | PiDroidExtension;
}

/**
 * Runs one tool of built-in `extension` in a faux turn (the model calls it with `args`, then answers) and reports its
 * result. Rust calls it to show that a tool an edit added is callable, with the recording host in place. The tool's
 * environment is the in-memory one the `tool_call` step uses.
 */
export async function runBuiltinTool(
  request: { extension: string; tool: string; args: Record<string, unknown> },
  host?: HostTable,
): Promise<{ ok: boolean; text: string }> {
  const before = swapHost(host ?? recordingHost().table);
  try {
    const files = new Map<string, string>();
    const turn = await within(STEP_MS, "the tool turn", () =>
      fauxTurn(
        [[request.extension, builtin(request.extension)]],
        [
          fauxAssistantMessage([fauxToolCall(request.tool, request.args as Parameters<typeof fauxToolCall>[1])], { stopReason: "toolUse" }),
          fauxAssistantMessage([fauxText("done")]),
        ],
        memoryEnv(files),
      ),
    );
    const result = turn.results.find(r => r.name === request.tool);
    if (turn.status !== "done" || result === undefined) {
      return { ok: false, text: `the turn ended ${turn.status} without a result for ${request.tool}` };
    }
    return { ok: !result.isError, text: result.text };
  } finally {
    swapHost(before);
  }
}

/** The a2ui document the `a2ui_render` step compiles. */
const SMOKE_UI = '<a2ui>\nsurface("smoke")\nroot = Column([t0])\nt0 = Text("smoke")\n</a2ui>';

/**
 * Runs the suite over `host` (the recording host when none is given), in the order above. Every step runs even after
 * one fails, so the agent sees all that is wrong at once; a step that throws or hangs fails that step only.
 */
export async function runSmoke(host?: HostTable, input: SmokeInput = {}): Promise<SmokeStep[]> {
  const before = swapHost(host ?? recordingHost().table);
  try {
    const steps: SmokeStep[] = [];
    steps.push(
      await step("boot", async () => {
        const faux = fauxProvider({ provider: "faux", models: [{ id: "m" }] });
        const models = createModels();
        models.setProvider(faux.provider);
        const harness = await Harness.open(new MemoryStorage(), { models, registry: createRegistry() }, ctx);
        try {
          await harness.createConversation(
            { ownership: { kind: "ownerless" }, agent: { model: { provider: "faux", modelId: "m" } } },
            ctx,
          );
        } finally {
          await harness.close(ctx);
        }
      }),
    );
    steps.push(
      await step("turn", async () => {
        const turn = await fauxTurn([], [fauxAssistantMessage([fauxText("smoke answer")])]);
        if (turn.status !== "done") throw new Error(`the turn ended ${turn.status}`);
        if (!turn.texts.some(t => t.includes("smoke answer"))) throw new Error("the model's answer is not in the transcript");
      }),
    );
    steps.push(
      await step("tool_call", async () => {
        const files = new Map<string, string>();
        const turn = await fauxTurn(
          [["fs-tools", builtin("fs-tools")]],
          [
            fauxAssistantMessage([fauxToolCall("write", { path: "/smoke.txt", content: "smoke" })], { stopReason: "toolUse" }),
            fauxAssistantMessage([fauxText("done")]),
          ],
          memoryEnv(files),
        );
        const result = turn.results.find(r => r.name === "write");
        if (turn.status !== "done" || result === undefined) throw new Error(`the turn ended ${turn.status} without a write result`);
        if (result.isError) throw new Error(`fs-tools write failed: ${result.text}`);
        if (files.get("/smoke.txt") !== "smoke") throw new Error("fs-tools write did not write the file");
      }),
    );
    steps.push(
      await step("a2ui_render", async () => {
        const { messages } = compileUi(SMOKE_UI);
        if (messages.length === 0) throw new Error("the document compiled to no messages");
        validatePayload([runtimeCatalog().transformedCatalog], messages as never);
      }),
    );
    steps.push(
      await step("tool_views", async () => {
        const problems = toolViewProblems(input.toolViews, runtimeCatalog().transformedCatalog, validatePayload as never);
        if (problems.length > 0) throw new Error(problems.join("; "));
        const n = Object.values(input.toolViews ?? {}).reduce((t, tools) => t + Object.keys(tools).length, 0);
        return `${n} tool views`;
      }),
    );
    steps.push(
      await step("builtin_names", async () => {
        const d = describeDerived();
        return `${Object.keys(d.builtins).length} built-ins`;
      }),
    );
    for (const group of input.hostGroups ?? []) {
      steps.push(
        await step(`host_${group}`, async () => {
          const probe = PROBES[group];
          if (probe === undefined) throw new Error(`the smoke suite has no probe for host group ${group}`);
          const got = await hostCall<Record<string, unknown>>(probe.fn, probe.args);
          if (probe.buf === true) {
            const data = (got as { data?: unknown }).data;
            if (!(data instanceof Uint8Array) || data.length !== 3) throw new Error(`${probe.fn} lost its byte buffer`);
          } else if (JSON.stringify(got) !== JSON.stringify(probe.reply)) {
            throw new Error(`${probe.fn} answered ${JSON.stringify(got)}`);
          }
          return probe.fn;
        }),
      );
    }
    return steps;
  } finally {
    swapHost(before);
  }
}
