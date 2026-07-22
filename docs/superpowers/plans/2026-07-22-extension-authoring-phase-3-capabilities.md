# Extension Authoring Security — Phase 3: Capability Manifest + Wrapper Scoping + Global Shadowing — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Turn the pin's `capabilities` field (recorded empty in Phase 2) into a real, declared-and-scoped capability model: extensions declare capabilities in a leading manifest comment; `wrapPiForExtension` grants a user bundle **only** its declared `pi.*`/`ctx.*` surface; ambient worker globals are shadowed in the bundle's `new Function` shim.

**Architecture:** A `parseCapabilityManifest(source)` reads a `/* @pidroid-manifest {json} */` block. At write-approval time the dispatcher parses it and records the declared capabilities into the Rust pin (Phase 2's `recordExtensionPin`, previously `[]`). At load time the loader passes the pin's (Rust-anchored) capabilities into a capability-aware `wrapPiForExtension`, which gates `pi.*` action methods and **intercepts the handler-registration methods** (`on`/`registerCommand`/`registerTool`/`registerShortcut`) to wrap the runner-minted `ctx` via `scopeCtx` — gating `ctx.ui.*` (dialogs) and the cross-session command-context methods. Built-in extensions receive a FULL capability set (unchanged behavior). The user-bundle `new Function` gains shadowed globals.

**Tech Stack:** TypeScript (worker realm, Vitest, Playwright, Android emulator suite). No Rust changes (the pin store + commands already carry `capabilities: Vec<String>` from Phase 2).

## Enforcement boundary — read this

Phase 3 capability scoping is a **guardrail against honest-but-buggy and naive-malicious code, NOT a sandbox** (spec §7.2, §10.1). The wrapper runs in the worker's main realm, which shares globals; a *deliberately* malicious bundle can climb the intrinsic ladder (`({}).constructor.constructor("return globalThis")()`) or reach ambient globals past shadowing. What Phase 3 delivers: (1) an extension that forgets to declare a capability fails **loudly and immediately**; (2) naive access to ambient egress/OPFS globals (`navigator.storage`, `fetch`, `WebSocket`) is shadowed to `undefined`. The real boundary remains Rust (fs sandbox + egress allowlist, Phase 1) and load-refusal (hash-pin, Phase 2). True in-realm capability *enforcement* is the v2 QuickJS isolation work (spec §10.3). **Do not describe Phase 3 as a sandbox in any comment/commit/doc.**

## Global Constraints

- **Phase 3 of 4** (spec §7, §10.1, §17.2-17.4). Capability *vocabulary* is fixed (below); do not invent new capabilities. `/reload` is Phase 4.
- **Capability vocabulary (fixed):** `events:current-session` (implicit default, always granted), `sessions:all`, `network`, `ui`, `register-tool`, `register-command`. Unknown capability strings in a manifest are ignored (dropped), not errors.
- **Built-ins declare minimal capabilities and are scoped by the SAME mechanism (dogfood).** There is NO `FULL`/bypass path. Each built-in registration carries a `capabilities` array (Task 4b table); the loader scopes a built-in exactly like a user bundle. A built-in that uses a capability it did not declare breaks **loudly** — that is the dogfood validation. A test that every default extension still loads and works under its declared caps is load-bearing. (`permission-gate` is NOT a pi-registered extension — it's invoked directly from `src/agent/gate-tool-def.ts` against a locally-injected UI, never through the `pi`/`ctx` surface — so it is **outside** the capability model; do not give it a manifest or a grant.)
- **Loader scopes from `pin.capabilities` (Rust-anchored), not a re-parse.** The manifest is parsed once at write time (dispatcher) into the pin; the hash-pin guarantees the loaded bundle's manifest matches. The loader uses `checkPin`'s returned `capabilities`. (The default `events:current-session` is applied at scoping time, so an empty pin array = default-only.)
- **`ctx.ui` (runtime dialogs) is gated by `ui`; `pi.ui.*` (pure A2UI tree builders added by the wrapper) is ALWAYS available** — they are different objects (spec §17.4). Do not gate the tree builders.
- **Loud failures.** A capability violation by honest code must throw a clear, named error (naming the extension + missing capability), not a bare `undefined is not a function` where avoidable.
- **#67 priming + Phase-2 order preserved.** Manifest parse at load happens on the already-read `source` string (no new OPFS read). The dispatcher's manifest parse happens on the already-decoded write content, before `recordExtensionPin`.
- **Android verification MANDATORY** (touches `src/agent/**`). Task 8 authors + (if emulator present) runs the Android spec; else REPORT BLOCKED.
- TS strict, `verbatimModuleSyntax`, `noUnusedLocals`/`noUnusedParameters`. Never import `@earendil-works/pi-ai/compat`. Do not reorder worker.ts leading imports. Model identifier not in any committed artifact.

---

## File Structure

- `src/agent/extension-capabilities.ts` — CREATE: `Capability` union, `ALL_CAPABILITIES`, `FULL_CAPABILITIES` sentinel set, `DEFAULT_CAPABILITIES`, `parseCapabilityManifest(source)`, `scopeCtx(ctx, caps)`.
- `src/agent/extension-host.ts` — MODIFY: `wrapPiForExtension` takes a `capabilities` arg (a `Set<Capability>` or the FULL sentinel); gate `pi.*` methods + intercept handler-registration methods to apply `scopeCtx`.
- `src/agent/mount/layer-dispatcher.ts` — MODIFY: parse the manifest from the write content and pass real capabilities to `recordExtensionPin` (replace `[]`).
- `src/agent/opfs-resource-loader.ts` — MODIFY: built-in loop → FULL caps; user loop → `pin.capabilities`; add global shadowing to the user-bundle `new Function`.
- Tests: `tests/extension-capabilities.test.ts`, `tests/extension-host-capabilities.test.ts`, `tests/extension-pin-record.test.ts` (extend), `tests/e2e/extension-capabilities.spec.ts`, `tests/android/extension-capabilities.spec.ts`.

---

## Interfaces (locked for this phase)

```ts
// src/agent/extension-capabilities.ts
export type Capability =
  | "events:current-session" | "sessions:all" | "network" | "ui" | "register-tool" | "register-command";
export const ALL_CAPABILITIES: readonly Capability[];
export const DEFAULT_CAPABILITIES: readonly Capability[]; // ["events:current-session"]
export type CapabilityGrant = Set<Capability>;  // NO FULL sentinel — built-ins declare caps too
/** Parse the leading `/* @pidroid-manifest {json} *​/` block. Missing/malformed → []. Unknown caps dropped. */
export function parseCapabilityManifest(source: string): { name?: string; capabilities: Capability[] };
/** Wrap a runner-minted ctx to gate ctx.ui (needs `ui`) and cross-session command methods (need `sessions:all`). */
export function scopeCtx<C extends object>(ctx: C, grant: CapabilityGrant): C;
/** Build the effective grant (declared caps ∪ the implicit default). */
export function toGrant(declared: readonly Capability[]): CapabilityGrant; // new Set([...declared, ...DEFAULT_CAPABILITIES])
```

```ts
// src/agent/extension-host.ts (changed signature — grant is REQUIRED now, no default)
export function wrapPiForExtension(
  extensionName: string, raw: ExtensionAPI, deps: ExtensionHostDeps, grant: CapabilityGrant,
): ExtensionAPI;
```

**Built-in capability declarations** (Task 4b — every built-in scoped by exactly these; `permission-gate` excluded, not a pi extension):

| Built-in | declared `capabilities` |
|---|---|
| `mobile-defaults` | `[]` |
| `undo-redo` | `["ui", "register-command"]` |
| `todo` | `["ui", "register-tool", "register-command"]` |
| `web-fetch` | `["register-tool", "network"]` |
| `anthropic-oauth` | `["network"]` |
| `sample-checklist` | `["ui", "register-command"]` |
| `sample-progress` | `["ui", "register-command"]` |
| `sample-form` | `["ui", "register-command"]` |
| `sample-formatting` | `["ui", "register-command"]` |
| `sample-slot-widget` | `["ui", "register-command"]` |
| `test-image` (seam-only) | `["register-tool"]` |

(No built-in needs `sessions:all`. Verify each declaration against the extension's real usage during Task 4b — an under-declaration will break that extension, which the default-extensions test must catch.)

Manifest example (a leading block comment; must appear before the factory code):
```js
/* @pidroid-manifest
{ "name": "memory", "capabilities": ["sessions:all", "network"] }
*/
module.exports = (pi) => { /* ... */ };
```

Capability → gated surface:
| Capability | Gates |
|---|---|
| `events:current-session` (default) | `pi.on` handler registration is always allowed; `ctx.sessionManager` (current-session reads) available |
| `sessions:all` | command-ctx `newSession`/`fork`/`navigateTree`/`switchSession` (cross-session/tree mutation) |
| `ui` | `ctx.ui.*` dialog methods; `pi.registerShortcut`; `pi.registerMessageRenderer`/`registerEntryRenderer` |
| `network` | `pi.registerProvider`/`unregisterProvider`, **and** a host-mediated `pi.fetch` — a Rust per-origin-gated buffered fetch (`netHostApi.fetchBuffered`) placed on the extension's `pi` **only when `network` is granted**, available to ANY declaring extension (built-in or user). Composes with per-origin approval (each origin is still approved in Rust — spec §17.3). Any extension that does network MUST declare `network`. |
| `register-tool` | `pi.registerTool` |
| `register-command` | `pi.registerCommand` |

(`pi.ui.*` tree builders, `pi.sendMessage`/`sendUserMessage`/`appendEntry` (current-session writes), and `pi.exec` (non-functional post-bash-retirement, spec §13) are NOT gated in v1.)

---

### Task 1: Capability vocabulary + `parseCapabilityManifest`

**Files:** Create `src/agent/extension-capabilities.ts`; Test `tests/extension-capabilities.test.ts`.

**Interfaces:** Produces `Capability`, `ALL_CAPABILITIES`, `DEFAULT_CAPABILITIES`, `FULL`/`CapabilityGrant`, `parseCapabilityManifest`. (`scopeCtx` lands in Task 3 — same file.)

- [ ] **Step 1: Write failing tests** — `tests/extension-capabilities.test.ts`:

```ts
import { describe, it, expect } from "vitest";
import { parseCapabilityManifest, ALL_CAPABILITIES } from "../src/agent/extension-capabilities";

describe("parseCapabilityManifest", () => {
  it("parses a leading @pidroid-manifest block", () => {
    const src = `/* @pidroid-manifest\n{ "name": "memory", "capabilities": ["sessions:all", "network"] }\n*/\nmodule.exports = () => {};`;
    expect(parseCapabilityManifest(src)).toEqual({ name: "memory", capabilities: ["sessions:all", "network"] });
  });
  it("returns empty caps for a missing manifest", () => {
    expect(parseCapabilityManifest("module.exports = () => {};").capabilities).toEqual([]);
  });
  it("returns empty caps for malformed JSON (never throws)", () => {
    expect(parseCapabilityManifest("/* @pidroid-manifest {not json} */").capabilities).toEqual([]);
  });
  it("drops unknown capabilities", () => {
    const src = `/* @pidroid-manifest {"capabilities":["ui","teleport","network"]} */`;
    expect(parseCapabilityManifest(src).capabilities.sort()).toEqual(["network", "ui"]);
  });
  it("dedupes and only accepts a leading block (ignores a manifest after code)", () => {
    const src = `module.exports = () => {};\n/* @pidroid-manifest {"capabilities":["ui"]} */`;
    expect(parseCapabilityManifest(src).capabilities).toEqual([]);
  });
  it("ALL_CAPABILITIES is the fixed vocabulary", () => {
    expect([...ALL_CAPABILITIES].sort()).toEqual(
      ["events:current-session","network","register-command","register-tool","sessions:all","ui"]);
  });
});
```

- [ ] **Step 2: Run to verify it fails** — `npx vitest run tests/extension-capabilities.test.ts` → FAIL (module missing).

- [ ] **Step 3: Implement** — `src/agent/extension-capabilities.ts`:

```ts
// src/agent/extension-capabilities.ts
//
// Capability vocabulary + manifest parsing + ctx scoping for user extension
// bundles. GUARDRAIL, not a sandbox (spec §7.2, §10.1): honest-but-buggy code
// fails loudly; the real boundary is Rust (fs sandbox + egress) and hash-pin.
export type Capability =
  | "events:current-session" | "sessions:all" | "network" | "ui" | "register-tool" | "register-command";

export const ALL_CAPABILITIES: readonly Capability[] = [
  "events:current-session", "sessions:all", "network", "ui", "register-tool", "register-command",
];
export const DEFAULT_CAPABILITIES: readonly Capability[] = ["events:current-session"];

export const FULL: unique symbol = Symbol("full-capabilities");
export type CapabilityGrant = Set<Capability> | typeof FULL;

const CAP_SET = new Set<string>(ALL_CAPABILITIES);
// A leading `/* @pidroid-manifest <json> */` block: whitespace, then the marker,
// then JSON up to the first `*/`. Anchored at string start (leading only).
const MANIFEST_RE = /^\s*\/\*\s*@pidroid-manifest\s*([\s\S]*?)\*\//;

export function parseCapabilityManifest(source: string): { name?: string; capabilities: Capability[] } {
  const m = MANIFEST_RE.exec(source);
  if (!m) return { capabilities: [] };
  let parsed: unknown;
  try { parsed = JSON.parse(m[1]!.trim()); } catch { return { capabilities: [] }; }
  if (typeof parsed !== "object" || parsed === null) return { capabilities: [] };
  const obj = parsed as { name?: unknown; capabilities?: unknown };
  const caps = Array.isArray(obj.capabilities)
    ? [...new Set(obj.capabilities.filter((c): c is Capability => typeof c === "string" && CAP_SET.has(c)))]
    : [];
  return { ...(typeof obj.name === "string" ? { name: obj.name } : {}), capabilities: caps };
}
```

- [ ] **Step 4: Run to verify it passes** — `npx vitest run tests/extension-capabilities.test.ts` → PASS.

- [ ] **Step 5: Commit**

```bash
git add src/agent/extension-capabilities.ts tests/extension-capabilities.test.ts
git commit -m "Add capability vocabulary + manifest parser"
```

---

### Task 2: Dispatcher records declared capabilities into the pin

**Files:** Modify `src/agent/mount/layer-dispatcher.ts`; Test extend `tests/extension-pin-record.test.ts`.

**Interfaces:** Consumes `parseCapabilityManifest` (Task 1). In `writeFile`, when recording a pin for an extension-bundle write, parse the manifest from the decoded content and pass its capabilities to `recordExtensionPin` instead of `[]`.

- [ ] **Step 1: Write failing test** — extend `tests/extension-pin-record.test.ts`: an approved write of a bundle whose source is `/* @pidroid-manifest {"capabilities":["ui","network"]} */\nmodule.exports=()=>{}` → `recordExtensionPin` called with `("<name>", <hash>, ["ui","network"])` (order-insensitive). A bundle with no manifest → `recordExtensionPin` called with `[]`.

- [ ] **Step 2: Run to verify it fails** — `npx vitest run tests/extension-pin-record.test.ts` → FAIL (still passes `[]`).

- [ ] **Step 3: Implement** — in `layer-dispatcher.ts`, import `parseCapabilityManifest` from `../extension-capabilities`. In the extension-bundle branch of `writeFile` (the `if (extMatch)` block), change:
```ts
      const decoded = new TextDecoder().decode(content);
      const hash = await sha256Hex(decoded);
      const caps = parseCapabilityManifest(decoded).capabilities;
      await this.recordExtensionPin(name, hash, caps);
```
(Reuse the single `decoded` for both the hash and the manifest — do not decode twice.)

- [ ] **Step 4: Run to verify it passes** — `npx vitest run tests/extension-pin-record.test.ts tests/mount-layer2-policy.test.ts` → PASS.

- [ ] **Step 5: Commit**

```bash
git add src/agent/mount/layer-dispatcher.ts tests/extension-pin-record.test.ts
git commit -m "Record declared capabilities into the extension pin at write-approval"
```

---

### Task 3: `scopeCtx` — capability-scoped ctx wrapper

**Files:** Modify `src/agent/extension-capabilities.ts` (add `scopeCtx`); Test `tests/extension-capabilities.test.ts` (extend).

**Interfaces:** Produces `scopeCtx(ctx, grant)` and finalizes the grant type. **Also in this task:** remove the interim `FULL` sentinel from `extension-capabilities.ts` (Task 1 shipped it), change `export type CapabilityGrant = Set<Capability>`, and add `export function toGrant(declared: readonly Capability[]): Set<Capability> { return new Set([...declared, ...DEFAULT_CAPABILITIES]); }`. `scopeCtx` returns a Proxy over `ctx` that:
- `get "ui"` → if grant lacks `ui`, return a **throwing proxy** whose any method access throws `"extension used ctx.ui.<m> without the 'ui' capability"`; else the real `ctx.ui`.
- `get` of a cross-session command method (`newSession`/`fork`/`navigateTree`/`switchSession`) → if grant lacks `sessions:all`, return a function that throws `"...without the 'sessions:all' capability"`; else the real method (bound).
- any other `get` → `Reflect.get` (bound if a function). `ctx.sessionManager` passes through (ReadonlySessionManager is current-session-scoped by type).

- [ ] **Step 1: Write failing tests** — extend `tests/extension-capabilities.test.ts` with a fake ctx `{ ui: { confirm: () => "real", notify: () => {} }, sessionManager: { getEntries: () => [1] }, switchSession: () => "switched", cwd: "/" }`:
  - `scopeCtx(ctx, new Set(["ui"]))`.ui.confirm() === "real"; `.switchSession()` throws /sessions:all/.
  - `scopeCtx(ctx, new Set())`.ui.confirm() throws /ui/; `.sessionManager.getEntries()` deep-equals `[1]` (current-session read always allowed); `.switchSession()` throws /sessions:all/; `.cwd === "/"`.
  - `scopeCtx(ctx, new Set(["sessions:all"]))`.switchSession() === "switched".
  - `toGrant(["ui"])` equals `new Set(["ui", "events:current-session"])` (default folded in).

- [ ] **Step 2: Run to verify it fails** — FAIL (scopeCtx missing).

- [ ] **Step 3: Implement** — add to `extension-capabilities.ts`:

```ts
const SESSIONS_ALL_METHODS = new Set(["newSession", "fork", "navigateTree", "switchSession"]);

function throwingUi(): unknown {
  return new Proxy({}, { get(_t, m) {
    return () => { throw new Error(`extension used ctx.ui.${String(m)} without the 'ui' capability`); };
  }});
}

export function scopeCtx<C extends object>(ctx: C, grant: CapabilityGrant): C {
  const has = (c: Capability) => grant.has(c);
  return new Proxy(ctx, {
    get(target, prop, receiver) {
      if (prop === "ui" && !has("ui")) return throwingUi();
      if (typeof prop === "string" && SESSIONS_ALL_METHODS.has(prop) && !has("sessions:all")) {
        return () => { throw new Error(`extension used ctx.${prop} without the 'sessions:all' capability`); };
      }
      const v = Reflect.get(target, prop, receiver);
      return typeof v === "function" ? v.bind(target) : v;
    },
  }) as C;
}
```

- [ ] **Step 4: Run to verify it passes** — `npx vitest run tests/extension-capabilities.test.ts` → PASS.

- [ ] **Step 5: Commit**

```bash
git add src/agent/extension-capabilities.ts tests/extension-capabilities.test.ts
git commit -m "Add scopeCtx: capability-gated ctx wrapper"
```

---

### Task 4: Capability-aware `wrapPiForExtension`

**Files:** Modify `src/agent/extension-host.ts`; Test `tests/extension-host-capabilities.test.ts`.

**Interfaces:** Consumes `scopeCtx`, `CapabilityGrant` (`Set<Capability>`), `Capability` (Tasks 1,3). New REQUIRED 4th param `grant: CapabilityGrant` (no default; built-ins and user bundles both pass a real Set). Always scope:
- Gate `pi.*` action methods: `registerTool`→`register-tool`, `registerCommand`→`register-command`, `registerProvider`/`unregisterProvider`→`network`, `registerShortcut`/`registerMessageRenderer`/`registerEntryRenderer`→`ui`. A gated-out method is replaced with a stub throwing `"extension '<name>' called <method> without the '<cap>' capability"`.
- Intercept handler-registration methods so the runner-minted ctx is scoped: wrap `on(ev, h)` → `raw.on(ev, (e, ctx) => h(e, scopeCtx(ctx, grant)))`; wrap `registerCommand(name, opts)` → scope `opts.handler`'s 2nd arg; wrap `registerTool(def)` → scope `def.execute`'s ctx (last arg); wrap `registerShortcut(key, opts)` → scope `opts.handler`'s arg. (Do this only when the method is granted; `on` is always granted.)
- Keep the existing `registerMessageRenderer` override + `pi.ui` tree-builder additions (but `registerMessageRenderer` now also requires `ui` — if not granted, the stub throws).
- **`network` → `pi.fetch` (host fetch surface):** when `network` is granted, set `wrapped.fetch = deps.netFetch` — a host-mediated buffered fetch (Rust per-origin-gated), injected via `ExtensionHostDeps`. When `network` is NOT granted, `pi.fetch` is absent (a bundle calling it gets `pi.fetch is not a function`). This is the single fetch surface for BOTH user extensions and (after Task 4b) built-in web-fetch — so a user-authored web-fetch works identically. `ExtensionHostDeps` gains `netFetch: <buffered-fetch type>` (read the type from web-fetch's current `netFetch` dep / `netHostApi.fetchBuffered`); worker.ts threads `netHostApi.fetchBuffered` into `extensionDeps`. Per-origin approval still happens in Rust `net_fetch.rs` at call time — declaring `network` grants the surface, not blanket egress.

- [ ] **Step 1: Write failing tests** — `tests/extension-host-capabilities.test.ts`. Build a fake `raw` ExtensionAPI recording calls (`on`, `registerTool`, `registerCommand`, `registerProvider`, `registerShortcut`). Assert:
  - `new Set(["register-tool","register-command","network","ui"])`: those methods all reach `raw` (a fully-declared extension works).
  - `new Set(["register-command"])`: `wrapped.registerCommand(...)` reaches `raw`; `wrapped.registerTool(...)` throws /register-tool/; `wrapped.registerProvider(...)` throws /network/.
  - `on` handler ctx is scoped: register an `on` handler, invoke the handler `raw` received with a fake ctx `{ switchSession: () => "x" }`, assert the extension's handler saw a ctx whose `switchSession()` throws /sessions:all/ (grant without sessions:all), or returns "x" (grant with sessions:all).
  - `pi.ui.Text` (tree builder) is present regardless of grant (not gated).
  - `network` grant (with `deps.netFetch` a spy) → `wrapped.fetch === deps.netFetch`; a grant WITHOUT `network` → `wrapped.fetch === undefined`.

- [ ] **Step 2: Run to verify it fails** — FAIL (no grant param / no gating).

- [ ] **Step 3: Implement** — extend `wrapPiForExtension` per the interface. Sketch:

```ts
import { scopeCtx, FULL, type CapabilityGrant, type Capability } from "./extension-capabilities";

const METHOD_CAP: Record<string, Capability> = {
  registerTool: "register-tool", registerCommand: "register-command",
  registerProvider: "network", unregisterProvider: "network",
  registerShortcut: "ui", registerEntryRenderer: "ui", // registerMessageRenderer handled below
};

export function wrapPiForExtension(extensionName: string, raw: ExtensionAPI, deps: ExtensionHostDeps, grant: CapabilityGrant): ExtensionAPI {
  const wrapped = /* existing shallow copy */;
  const denied = (method: string, cap: Capability) => () => {
    throw new Error(`extension '${extensionName}' called ${method} without the '${cap}' capability`);
  };
  const granted = (cap: Capability) => grant.has(cap);

  for (const [method, cap] of Object.entries(METHOD_CAP)) {
    if (typeof (raw as any)[method] === "function" && !granted(cap)) wrapped[method] = denied(method, cap);
  }
  // Intercept handler-registration to scope ctx (`on` always allowed via the events:current-session default).
  wrapped["on"] = (ev: unknown, h: (e: unknown, ctx: object) => unknown) =>
    (raw as any).on(ev, (e: unknown, ctx: object) => h(e, scopeCtx(ctx, grant)));
  if (granted("register-command")) {
    wrapped["registerCommand"] = (name: string, opts: any) =>
      (raw as any).registerCommand(name, { ...opts, handler: (args: string, ctx: object) => opts.handler(args, scopeCtx(ctx, grant)) });
  }
  if (granted("register-tool")) {
    wrapped["registerTool"] = (def: any) =>
      (raw as any).registerTool({ ...def, execute: (...a: any[]) => def.execute(...a.slice(0, -1), scopeCtx(a[a.length - 1], grant)) });
  }
  if (granted("ui")) {
    wrapped["registerShortcut"] = (key: unknown, opts: any) =>
      (raw as any).registerShortcut(key, { ...opts, handler: (ctx: object) => opts.handler(scopeCtx(ctx, grant)) });
  }
  if (granted("network") && deps.netFetch) wrapped["fetch"] = deps.netFetch;  // host fetch surface (Rust per-origin-gated)
  // existing registerMessageRenderer override — wrap so it throws when !granted("ui"):
  wrapped["registerMessageRenderer"] = granted("ui")
    ? /* existing renderer-map override */
    : denied("registerMessageRenderer", "ui");
  // existing pi.ui tree-builder block (UNCHANGED — always available)
  return wrapped;
}
```

Verify against the real `ExtensionAPI` signatures (arg positions: `registerTool(def)` with `def.execute(id, params, signal, onUpdate, ctx)` — ctx is the LAST arg; `registerCommand(name, {handler:(args, ctx)})`; `registerShortcut(key, {handler:(ctx)})`; `on(event, (event, ctx))`). Read `node_modules/@earendil-works/pi-coding-agent/dist/core/extensions/types.d.ts` to confirm exact shapes before finalizing.

- [ ] **Step 4: Run to verify it passes** — `npx vitest run tests/extension-host-capabilities.test.ts` → PASS. Also run any existing `extension-host` test to confirm FULL-grant parity.

- [ ] **Step 5: Commit**

```bash
git add src/agent/extension-host.ts tests/extension-host-capabilities.test.ts
git commit -m "Capability-scope wrapPiForExtension (grant is a required Set)"
```

---

### Task 4b: Built-in extensions declare their capabilities (dogfood)

**Files:** Modify `src/agent/opfs-resource-loader.ts` (`BuiltInExtension` type), `src/agent/worker.ts` (the built-in list). Test: `tests/default-extensions-capabilities.test.ts` + the existing default-extensions journey/unit tests must stay green.

**Interfaces:** Consumes `Capability` (Task 1). Add `capabilities: readonly Capability[]` to the `BuiltInExtension` type. Each entry in worker.ts's built-in list declares its minimal caps per the **Interfaces** table above. The loader (Task 6) will pass `toGrant(builtin.capabilities)` into `wrapPiForExtension`.

The declarations (verify each against the extension's real usage — an under-declaration breaks that extension, which the tests below must catch):
`mobile-defaults: []`, `undo-redo: ["ui","register-command"]`, `todo: ["ui","register-tool","register-command"]`, `web-fetch: ["register-tool","network"]`, `anthropic-oauth: ["network"]`, `sample-checklist / sample-progress / sample-form / sample-formatting / sample-slot-widget: ["ui","register-command"]`, `test-image: ["register-tool"]`. (`permission-gate` is NOT in this list — it's not a pi extension.)

**Migrate web-fetch to `pi.fetch` (Step 2b — dogfood).** web-fetch currently gets `netFetch` injected as a bespoke factory dep (`webFetchFactory({ netFetch: netHostApi.fetchBuffered })` in `worker.ts`) and calls `deps.netFetch(...)`. Change web-fetch's factory to use **`pi.fetch(...)`** instead — the SAME host-mediated fetch a user extension gets from the `network` capability (Task 4). Drop the `netFetch` factory dep from `webFetchFactory` and from its worker.ts construction. Now web-fetch's `network` declaration is truly load-bearing: without it, `pi.fetch` is absent and its tool fails — real dogfood, and it proves a user-authored web-fetch works identically. Update any web-fetch unit test to the `pi.fetch` shape (inject a fake `pi.fetch`). `pi.fetch`'s implementation + wiring is Task 4 (below) — do Task 4 first, then this migration.

- [ ] **Step 1: Add the field** — add `capabilities: readonly Capability[]` to `BuiltInExtension` (import `Capability` from `./extension-capabilities`). This will make every existing built-in registration in worker.ts a type error until they declare — that is intended.

- [ ] **Step 2: Declare caps in worker.ts** — add the `capabilities` array to each built-in entry per the table.

- [ ] **Step 3: Write the dogfood test** — `tests/default-extensions-capabilities.test.ts`: for each built-in, assert its declared `capabilities` is a subset of `ALL_CAPABILITIES`, and (the load-bearing check) that loading the built-in under `toGrant(its caps)` does not throw a capability error when it registers its tools/commands/renderers. Model the loading harness on an existing default-extension test (`tests/*default-extensions*` or `tests/worker-extension-session-replacement.test.ts`). If fully invoking a built-in's handlers in the node env is impractical, at minimum assert the wrapped `pi` it receives has its declared registration methods present (not the throwing stub) and its undeclared ones stubbed.

- [ ] **Step 4: Run** — `npm run build` (the `BuiltInExtension` field forces every declaration) + `npm test` (default-extensions tests green — a mis-declared built-in fails here, which is the dogfood working).

- [ ] **Step 5: Commit**

```bash
git add src/agent/opfs-resource-loader.ts src/agent/worker.ts tests/default-extensions-capabilities.test.ts
git commit -m "Built-in extensions declare minimal capabilities (dogfood)"
```

---

### Task 5: Global shadowing in the user-bundle `new Function`

**Files:** Modify `src/agent/opfs-resource-loader.ts`; Test `tests/extension-pin-verify.test.ts` (extend) or a new `tests/extension-global-shadowing.test.ts`.

**Interfaces:** The user-bundle `new Function("module","exports",source)(mod, mod.exports)` gains shadowed ambient-global params (`undefined`), for USER bundles only (built-ins are never eval'd). Shadowed names: `navigator, self, globalThis, fetch, WebSocket, XMLHttpRequest, importScripts, indexedDB, caches`.

- [ ] **Step 1: Write failing test** — a user bundle whose factory captures `typeof navigator` / `typeof fetch` and exposes them; assert the loaded extension sees `undefined` for those (i.e. shadowing applied). Model OPFS setup on `tests/extension-pin-verify.test.ts` (inject an approving `checkPin`).

- [ ] **Step 2: Run to verify it fails** — FAIL (globals not shadowed).

- [ ] **Step 3: Implement** — in `opfs-resource-loader.ts`, define once (module scope): `const SHADOWED_GLOBALS = ["navigator","self","globalThis","fetch","WebSocket","XMLHttpRequest","importScripts","indexedDB","caches"] as const;`. Change the eval to:
```ts
      const fn = new Function("module", "exports", ...SHADOWED_GLOBALS, source);
      fn(mod, mod.exports, ...SHADOWED_GLOBALS.map(() => undefined));
```
Add a comment: guardrail not a wall (`globalThis` reachable via `Function("return this")()`); see spec §10.1.

- [ ] **Step 4: Run to verify it passes** — `npx vitest run <shadowing test>` → PASS.

- [ ] **Step 5: Commit**

```bash
git add src/agent/opfs-resource-loader.ts tests/*shadow*.test.ts
git commit -m "Shadow ambient worker globals in the user-bundle CJS shim"
```

---

### Task 6: Wire the loader (grants + effective caps)

**Files:** Modify `src/agent/opfs-resource-loader.ts`; Test build + suite.

**Interfaces:** Built-in factory loop → `wrapPiForExtension(name, rawPi, deps, toGrant(builtin.capabilities))`. User `.js` loop → `wrapPiForExtension(extensionName, rawPi, deps, toGrant(pin.capabilities as Capability[]))`. Both paths use the SAME `toGrant(declared)` (declared ∪ default) — dogfood: built-ins go through the identical scoping. `pin` is the `checkPin` result already in hand. Import `toGrant`, `Capability` from `./extension-capabilities`.

- [ ] **Step 1: Implement** — update both `wrapPiForExtension(...)` call sites (built-in `:151`, user `:203`). Built-in site passes `toGrant(builtin.capabilities)` (the declaration added in Task 4b); user site passes `toGrant(pin.capabilities)` (populated from the manifest by Task 2, flowing through the Rust pin). No `FULL` anywhere.

- [ ] **Step 2: Verify build + suite** — `npm run build && npm test`. Fix any test that constructed `wrapPiForExtension` with 3 args and now needs a grant (default param is `FULL`, so most compile; a test asserting user-bundle scoping should pass an explicit Set).

- [ ] **Step 3: Commit**

```bash
git add src/agent/opfs-resource-loader.ts
git commit -m "Wire capability grants into extension loading (built-in FULL, user from pin)"
```

---

### Task 7: Playwright E2E — capability scoping

**Files:** Create `tests/e2e/extension-capabilities.spec.ts`; extend the mock if needed.

- [ ] **Step 1: Write the spec** — drive an approved write of a user bundle with a manifest declaring, say, `["register-command"]` (so its `/cmd` registers) but NOT `register-tool`; assert: the command works, and a bundle attempting `registerTool` without the cap surfaces a loud error (extension-error diagnostic). Also assert an ambient-global access (`navigator.storage`) is `undefined` inside the bundle. Ensure the e2e pin mock records the manifest capabilities (mirror the dispatcher: the mock's `pin_extension` stores capabilities; the write flow records them — verify the mock carries them through to `check_extension_pin`). Model on `tests/e2e/extension-pin.spec.ts`.

- [ ] **Step 2: Run** — `PIDROID_PW_CHROMIUM_PATH=/opt/pw-browsers/chromium-1194/chrome-linux/chrome npm run test:e2e -- extension-capabilities`. Expected PASS.

- [ ] **Step 3: Commit**

```bash
git add tests/e2e/extension-capabilities.spec.ts tests/e2e/fixtures/tauri-mock.ts
git commit -m "E2E: extension capability scoping (declared works, undeclared refused, globals shadowed)"
```

---

### Task 8: Android emulator verification (MANDATORY)

**Files:** Create `tests/android/extension-capabilities.spec.ts`.

- [ ] **Step 1: Ensure an emulator** — `$HOME/Android/Sdk/platform-tools/adb devices`; start one if absent. If genuinely unavailable, author + `tsc`-verify the spec and REPORT BLOCKED (defer the on-device run to CI) — do NOT fabricate a pass.

- [ ] **Step 2: Write the spec** — model on `tests/android/extension-pin.spec.ts` + `tests/android/extension-loading.spec.ts`. Real IPC: write a manifest-bearing bundle, record its pin (with capabilities) via the real `pin_extension` + in-page SHA-256, reload → the declared capability works and an undeclared-capability call surfaces a real error; assert `navigator.storage` is `undefined` in the loaded bundle. Cover the default-manifest (empty caps) case too.

- [ ] **Step 3: Run** — `npm run test:android -- extension-capabilities`. Expected PASS (or BLOCKED with the spec authored).

- [ ] **Step 4: Commit**

```bash
git add tests/android/extension-capabilities.spec.ts
git commit -m "Android: extension capability scoping + global shadowing over real IPC"
```

---

### Task 9: Docs + final verification

**Files:** Modify `docs/architecture/security.md` (+ spec §7 status note).

- [ ] **Step 1:** Update `security.md`: extensions now declare capabilities in a leading manifest; the pin records them; the loader grants a user bundle only its declared `pi.*`/`ctx.*` surface and shadows ambient globals. Frame precisely as a **guardrail, not a sandbox** (honest-but-buggy fails loud; a deliberately malicious bundle can still escape in-realm — the real boundary is Rust + hash-pin; true enforcement is v2 QuickJS, spec §10.3). Built-ins are trusted (FULL). Reference spec §7, §10.1, §17.2-17.4.

- [ ] **Step 2: Full verification** — capture real output: `npm run build`, `npm test` (counts; the `net-fetch-host-api` timeout is a known flake — confirm in isolation if it appears), `cd src-tauri && cargo test && cargo check`. Note `npm run test:android` run/BLOCKED per Task 8.

- [ ] **Step 3: Commit + push**

```bash
git add docs/architecture/security.md docs/superpowers/specs/2026-07-21-extension-authoring-security-design.md
git commit -m "Document capability manifest + wrapper scoping (Phase 3)"
git push -u origin claude/extension-authoring-security-l2rqy4
```

---

## Self-Review notes

- **Spec coverage (§14 Phase-3 slice):** manifest parsing (Task 1) ✓; `wrapPiForExtension` capability scoping (Tasks 3-4) ✓; global shadowing §10.1 (Task 5) ✓; capabilities recorded on the pin (Task 2, closing Phase-2's `[]`) ✓.
- **Built-ins dogfood the model:** each built-in declares minimal caps (Task 4b) and is scoped by the SAME `toGrant`→`wrapPiForExtension` path as user bundles (Task 6) — no `FULL`/bypass. A mis-declared built-in breaks loudly (default-extensions test, Task 4b Step 3), which is the validation. `permission-gate` is excluded (invoked from `gate-tool-def.ts`, not a pi extension).
- **Rust-anchored caps (user bundles):** loader scopes from `pin.capabilities` (Rust-owned, hash-guaranteed to match the source manifest), not a load-time re-parse — one parse at write (Task 2). Built-in caps come from their code-level declaration (Task 4b), not a pin.
- **`FULL` removed:** the interim sentinel Task 1 shipped is deleted in Task 3; `CapabilityGrant = Set<Capability>` everywhere.
- **Guardrail framing** honored in code comments (Task 5) + docs (Task 9); no "sandbox" claims.
- **ctx-delivery crux** handled by intercepting the registration methods (Task 4), the only seam — the runner's `createContext` is vendored and not injectable.
- **Type/name consistency:** `Capability` union ↔ manifest strings ↔ `METHOD_CAP`/`SESSIONS_ALL_METHODS`; `FULL` sentinel used by built-in loop; `scopeCtx(ctx, grant)` signature matches Task 4 call sites.
