// The headless agent over Pi Durable: one Harness on host SQLite with a root conversation on the configured
// provider (v1: Anthropic), working in the VFS (`/workspace`) with the `fs-tools` extension.
// The API key never enters JS: auth resolves `apiKeyEnv` to the placeholder, which Rust egress swaps for the key.
import { AssistantEntry, Harness, UserEntry, createRegistry } from "@earendil-works/pi-durable";
import type { Conversation, Cursor, EntryRecord, Report } from "@earendil-works/pi-durable";
import { SqliteStorage } from "@earendil-works/pi-durable/storage/sqlite";
import { createModels } from "@earendil-works/pi-ai/models";
import { anthropicProvider } from "@earendil-works/pi-ai/providers/anthropic";
import { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";
import { hostSqliteDatabase } from "./storage.ts";
import { vfsEnv } from "./vfs-env.ts";
import { FsTools } from "./builtins/fs-tools/index.ts";

/**
 * From Rust's `ProviderConfig`: `provider` and `modelId` pick the model, and pi-ai's auth lookup of `apiKeyEnv` gets
 * `placeholder` (`pidroid-secret:<provider>`). `retryBaseDelayMs` overrides Durable's retry backoff base (tests use a
 * small value); unset keeps its default.
 */
export type BootConfig = {
  dbName: string;
  modelId: string;
  provider: string;
  apiKeyEnv: string;
  placeholder: string;
  retryBaseDelayMs?: number;
};
export type TranscriptLine = { role: "user" | "assistant"; text: string };

let harness: Harness | undefined;
let root: Conversation | undefined;
const reports: Report[] = [];
/** Highest `restarts` among the live task records right after `Harness.open` recovered them. */
let bootRestarts = 0;

/** Highest `restarts` among live task records (`Harness.inspect`: reads only, runs nothing). */
async function liveRestarts(h: Harness): Promise<number> {
  const { tasks } = await h.inspect(BACKGROUND_CONTEXT);
  return tasks.reduce((n, t) => Math.max(n, t.record.restarts ?? 0), 0);
}

function booted(): { harness: Harness; root: Conversation } {
  if (!harness || !root) throw new Error("not booted");
  return { harness, root };
}

export async function boot(cfg: BootConfig): Promise<void> {
  if (harness) throw new Error("already booted");
  // v1 bundles the Anthropic provider only (OD-30).
  if (cfg.provider !== "anthropic") throw new Error(`unsupported provider ${cfg.provider}`);
  const models = createModels({
    authContext: {
      env: async n => (n === cfg.apiKeyEnv ? cfg.placeholder : undefined),
      fileExists: async () => false,
    },
  });
  models.setProvider(anthropicProvider());
  const registry = createRegistry();
  registry.install(FsTools);
  const storage = await SqliteStorage.open(await hostSqliteDatabase(cfg.dbName));
  const h = await Harness.open(
    storage,
    {
      models,
      registry,
      env: vfsEnv,
      settings: cfg.retryBaseDelayMs === undefined ? {} : { retry: { baseDelayMs: cfg.retryBaseDelayMs } },
      onReport: r => {
        reports.push(r);
      },
    },
    BACKGROUND_CONTEXT,
  );
  // Open recovers each task left `running` as `pending` with `restarts + 1`; read them before anything (root
  // included) can enable scheduling, which clears the count once a task progresses.
  bootRestarts = await liveRestarts(h);
  root = await h.root(BACKGROUND_CONTEXT, {
    agent: { model: { provider: cfg.provider, modelId: cfg.modelId }, cwd: "/workspace" },
  });
  harness = h;
}

export async function submit(text: string, requestId: string): Promise<void> {
  const { root } = booted();
  const submission = await root.submit({ type: "input", content: text, requestId }, BACKGROUND_CONTEXT);
  const settled = await submission.wait(BACKGROUND_CONTEXT);
  if (settled.status === "unanswered") throw new Error(`Unanswered: ${settled.reason}`);
}

export async function resume(): Promise<void> {
  const { harness } = booted();
  harness.resume();
  await harness.waitForIdle(BACKGROUND_CONTEXT);
}

function textOf(entry: EntryRecord): string {
  return (entry.model ?? [])
    .map(m => {
      if (m.role !== "user" && m.role !== "assistant") return "";
      if (typeof m.content === "string") return m.content;
      return m.content.map(b => (b.type === "text" ? b.text : "")).join("");
    })
    .join("");
}

export async function transcript(): Promise<TranscriptLine[]> {
  const { root } = booted();
  const out: TranscriptLine[] = [];
  let cursor: Cursor | undefined;
  do {
    const page = await root.entries({ order: "ascending" }, 100, cursor, BACKGROUND_CONTEXT);
    for (const e of page.items) {
      if (UserEntry.is(e)) {
        out.push({ role: "user", text: textOf(e) });
      } else if (AssistantEntry.is(e)) {
        const m = e.model?.[0];
        const stop = m && m.role === "assistant" ? m.stopReason : undefined;
        if (stop !== "aborted" && stop !== "error") out.push({ role: "assistant", text: textOf(e) });
      }
    }
    cursor = page.next;
  } while (cursor);
  return out;
}

export async function restartCount(): Promise<number> {
  const { harness } = booted();
  let n = Math.max(bootRestarts, await liveRestarts(harness));
  for (const r of reports) if (r.kind === "task_interrupted") n = Math.max(n, r.restarts);
  return n;
}

/** Closes the harness and with it its storage. Later calls fail with "not booted"; a no-op when not booted. */
export async function close(): Promise<void> {
  const h = harness;
  harness = undefined;
  root = undefined;
  if (h) await h.close(BACKGROUND_CONTEXT);
}
