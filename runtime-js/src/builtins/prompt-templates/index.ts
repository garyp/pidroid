// The `prompt-templates` built-in (plan 2f; spec decision 10): `/name args` prompt templates, a port of
// pi-coding-agent 1.8.0's `dist/core/prompt-templates.js`. The format and expansion are `format.ts` (Task 1), the
// directory read `discover.ts`; this file holds the extension, the cached list the composer's sheet shows
// (`promptTemplates`) and the fresh read a submission expands (`templateContent`, used by `harness-adapter.ts`).
//
// `tools: []` is there because the build's built-in check (`src/extension-shape.js`) only recognises an extension that
// has a tools, hooks, sections, wraps or tasks array. The built-in adds no tool and no prompt section (spec "Prompt templates").
//
// The list is cached, and the cache is dropped by Durable's own `ExecutionEnv.watch` on `/files/prompts` (pi-durable
// 1.8.0 `dist/env/index.d.ts` L61-96, L222), exactly as the `skills` built-in does (`builtins/skills/index.ts`
// L307-335): the watch starts before each scan, so no change made during the scan is missed; a scan that overlapped a
// change is used once and not kept; without a watch nothing is cached and every call scans. The watch is not
// recursive: templates are the root's direct children, and a non-recursive VFS watch reports changes to them
// (`core/pidroid-core/src/vfs/watch.rs` header).
//
// What a submission sends is never the cache: `templateContent` reads the file again, so a template edited after the
// sheet listed it sends what it says now. Rust caps and cleans the list (`crate::templates::cap_templates`); this
// list is display data only.
import { BACKGROUND_CONTEXT, type Context } from "@earendil-works/chord/context";
import { defineExtension } from "@earendil-works/pi-durable";
import type { ExecutionEnv, FileChange, FileWatcher } from "@earendil-works/pi-durable/env";
import { DEFAULT_CWD, VfsExecutionEnv } from "../../vfs-env.ts";
import { MAX_TEMPLATES, MAX_TEMPLATE_BYTES, discoverTemplates, readTemplateFile } from "./discover.ts";
import { type PromptTemplate, type TemplateDiagnostic, isTemplateName, templateFromText } from "./format.ts";

export { MAX_TEMPLATES, MAX_TEMPLATE_BYTES };

/** Where the user's templates are: `<name>.md` directly inside. */
export const PROMPTS_DIR = "/files/prompts";
/** The most UTF-8 bytes a template's expansion may be (`harness-adapter.ts` `submit`). */
export const MAX_EXPANDED_BYTES = 262144;

/** One row of the composer's Prompts section. */
export type TemplateRow = { name: string; description: string; argumentHint?: string };

/** What the built-in reads, replaceable in tests only (`debugTemplatesDeps`): the root and the environment. */
export type TemplatesDeps = { root: string; env(): ExecutionEnv };

const DEFAULT_DEPS: TemplatesDeps = {
  root: PROMPTS_DIR,
  // The VFS, naming no tool call.
  env: () => new VfsExecutionEnv(DEFAULT_CWD),
};
let deps: TemplatesDeps = DEFAULT_DEPS;

type Discovered = { templates: TemplateRow[]; diagnostics: TemplateDiagnostic[] };

/** The last scan, while the watch vouches for it. */
let cache: Discovered | undefined;
/** The scan in progress, which concurrent calls share. */
let scanning: Promise<Discovered> | undefined;
/** Moves on every reported change; a scan that saw it move is not cached. */
let epoch = 0;
/** The watch on the root, once one is running. */
let watcher: FileWatcher | undefined;
/** Set by `stopTemplates`: no watch starts after it. */
let stopped = false;

/** Drops the cache (the next call scans again). */
function changed(change: FileChange, from: FileWatcher | undefined): void {
  epoch++;
  cache = undefined;
  // A failed watch reports nothing more: the next scan starts a new one.
  if (change.kind === "failed" && watcher === from) watcher = undefined;
}

/** Starts the watch unless one runs (watch first, then scan: no change made during the scan is missed). */
async function ensureWatch(): Promise<void> {
  if (watcher !== undefined || stopped) return;
  let started: FileWatcher | undefined;
  const res = await deps.env().watch([{ path: deps.root }], change => changed(change, started), BACKGROUND_CONTEXT);
  // Without a watch (for example past the VFS's watch budget) nothing is cached: every call scans.
  if (!res.ok) return;
  started = res.value;
  if (stopped) {
    await started.stop(BACKGROUND_CONTEXT).catch(() => {});
    return;
  }
  watcher = started;
}

async function scan(): Promise<Discovered> {
  const found = await discoverTemplates(deps.env(), deps.root, BACKGROUND_CONTEXT);
  const templates = found.templates.map(t => ({
    name: t.name,
    description: t.description,
    ...(t.argumentHint === undefined ? {} : { argumentHint: t.argumentHint }),
  }));
  return { templates, diagnostics: found.diagnostics };
}

/**
 * The templates in `/files/prompts` for the composer's sheet, by name, with the diagnostics reading them gave (Rust
 * logs those: plan 2f Decision 11). Cached while the watch vouches for it.
 */
export function promptTemplates(): Promise<Discovered> {
  if (cache !== undefined) return Promise.resolve(cache);
  if (scanning === undefined) {
    const run = async (): Promise<Discovered> => {
      await ensureWatch().catch(() => {});
      const started = epoch;
      const found = await scan();
      // A scan that overlapped a change is used once and not kept.
      if (started === epoch && watcher !== undefined) cache = found;
      return found;
    };
    scanning = run().finally(() => {
      scanning = undefined;
    });
  }
  return scanning;
}

/**
 * Template `name`, read now from `/files/prompts/<name>.md` (never the cache). `NotFound: no prompt named <name>` when
 * the name is not a template name, or the file is missing, unreadable, over `MAX_TEMPLATE_BYTES` or not a template
 * (a malformed frontmatter block).
 */
export async function templateContent(name: string, context: Context): Promise<PromptTemplate> {
  const notFound = new Error(`NotFound: no prompt named ${name}`);
  if (!isTemplateName(name)) throw notFound;
  const filePath = `${deps.root}/${name}.md`;
  const read = await readTemplateFile(deps.env(), filePath, context);
  if (!read.ok) throw notFound;
  const { template } = templateFromText(filePath, read.text);
  if (template === null) throw notFound;
  return template;
}

/** Lists once at boot in the background, so the first sheet does not wait for the scan. */
export function primeTemplates(): void {
  stopped = false;
  void promptTemplates().catch(() => {});
}

/** Stops the watch as the runtime closes; no watch starts after it. */
export async function stopTemplates(): Promise<void> {
  stopped = true;
  const w = watcher;
  watcher = undefined;
  cache = undefined;
  if (w !== undefined) await w.stop(BACKGROUND_CONTEXT).catch(() => {});
}

/**
 * Test-only: replaces what the built-in reads (`deps` over `DEFAULT_DEPS`; none restores the defaults), after stopping
 * any watch and clearing the cache.
 */
export async function debugTemplatesDeps(partial?: Partial<TemplatesDeps>): Promise<void> {
  await stopTemplates();
  await scanning?.catch(() => undefined);
  deps = partial === undefined ? DEFAULT_DEPS : { ...DEFAULT_DEPS, ...partial };
  epoch++;
  stopped = false;
}

export const PromptTemplates = defineExtension({ name: "prompt-templates", tools: [] });
