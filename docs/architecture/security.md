# Security Architecture

How PiDroid enforces its security model. The one-sentence summary: **the security boundary lives in Rust, not JS**. Read this before adding or modifying any Tauri command, capability, or permission-gating logic.

**Related docs:** `docs/architecture/oauth-flow.md` (token storage, bearer injection), `docs/architecture/foreground-service.md` (IPC bridge security note).

---

## Threat Model in Brief

PiDroid runs an AI agent with real filesystem write capabilities on a personal device. The threat surface has two parts:

1. **Agent misbehaviour**: the agent (running in a Web Worker) could be manipulated by a malicious LLM response or extension into writing to sensitive paths, calling unexpected providers, or exfiltrating data.
2. **Renderer compromise**: a vulnerability in a bundled extension or the React UI could attempt to reach the network directly, read arbitrary files, or escalate privileges.

Both are addressed by placing enforcement in Rust, where the agent worker and UI renderer cannot bypass it.

---

## The Sandbox: `fs_bridge.rs`

All file operations go through `fs_bridge.rs`. The sandbox root is `app.path().app_data_dir()` (on Android: `/data/data/app.pidroid/files/`).

**Path validation** (`validated_path_impl`) runs in two passes:

1. **Syntactic rejection**: any path component equal to `..` is rejected before any filesystem access. This catches obvious traversal attempts.
2. **Canonicalize + bounds check**: the path is resolved to the deepest existing directory, canonicalized (symlinks resolved), the non-existing suffix re-appended, then the result is checked against the canonical sandbox root with `starts_with`. A second canonicalization is applied if the final path already exists, to catch symlink-in-leaf escapes. Both checks fail with a clear error.

The bionic libc quirk (ENOTDIR on `canonicalize` for file-path final components) is handled by the walk-up-to-existing-directory approach.

**Dangerous path classification** (`classify_dangerous`) maps paths to approval scopes:

| Path pattern | Approval scope |
|---|---|
| `extensions/*.ts` | `write_extensions` |
| `extensions/.approvals.json` | `write_approvals` |
| `settings.json` | `write_settings` |
| `.stronghold/**`, `.vault-salt` | `write_stronghold` |
| `exports/**` | `write_export` |

Write commands (`fs_write_bytes`, `fs_mkdir`, `fs_remove`) call `enforce_approval` before proceeding. Read commands have no approval requirement.

`fs_read_bytes`/`fs_write_bytes` are byte-only — the text-only `fs_read_file`/`fs_write_file` commands were deleted in the [binary bridge](../superpowers/specs/2026-07-18-binary-bridge-fs-fetch-design.md) work; all text encoding/decoding now happens guest-side. Bytes cross the Tauri boundary as a raw `tauri::ipc::Response`/invoke body (`fs_read_bytes`) or a length-prefixed envelope (`fs_write_bytes`, meta `{path}` + payload — see `src/lib/binary-envelope.ts` / `src-tauri/src/binary_envelope.rs`), never JSON-embedded. Sandbox path validation and approval gating are unchanged by this — both still run in Rust, on the same commands, before any bytes are read or written.

---

## OPFS Mounts: Per-Category Layer-2 Policy (`LayerDispatcher`)

`/home/user/.pi` is a JS-side mount (the `OpfsDriver`, not `fs_bridge`) — Rust records the prefix→driver mapping in the mount registry but never serves this traffic itself. Historically this whole mount was excluded from the agent-facing layers via a driver-kind allowlist (`js:opfs` disallowed), reachable only by layer 1 (pi-coding-agent's internal sync I/O). **It is now split into per-category sub-mounts, each carrying its own per-mount policy** (access control is keyed on the policy, never on driver kind — design § 6), registered in `src-tauri/src/lib.rs` and enforced worker-side by `LayerDispatcher` (`src/agent/mount/layer-dispatcher.ts`):

| Sub-mount | Layer-2 read | Layer-2 write |
|---|---|---|
| `/home/user/.pi/resources` (extensions/skills/prompts) | allow | allow, **with approval** (`write_extensions`) |
| `/home/user/.pi/settings` | allow | allow, **with approval** (`write_settings`) |
| `/home/user/.pi/models.json` | allow | deny (read-only) |
| `/home/user/.pi/agent/sessions` (conversation history) | **deny** | **deny** |
| `/home/user/.pi/extensions` (legacy OPFS ledger dir — dead mount, see below) | **deny** | **deny** |
| `/home/user/.pi` (base, catch-all) | **deny** | **deny** |

Each mount's policy (`layer1_read` / `layer1_write` / `layer2_read` / `layer2_write` / `requires_write_approval`, defined in `src-tauri/src/mount/capabilities.rs`) is serialized into the mount snapshot the worker boots with (longest-prefix match resolves e.g. a `resources/extensions/foo.js` path to the `resources` sub-mount, not the base `.pi` catch-all). `LayerDispatcher.decide()` looks up `layer2FromEntry(entry)` for every read/write; a write whose entry has `requiresApproval` calls the worker's `ensureApproved(action, target)` gate **before** dispatching to the JS driver, which invokes the Rust `approval_enforce` command against the same `ApprovalStore` used by `fs_bridge`'s sandbox writes (request → grant → check, see below) — so the JS-mount write-gate and the Rust-mount write-gate share one approval ledger and one UX.

**The `javascript` tool shares this layer.** Its `fs.*` is backed by the same `LayerDispatcher`, so it reaches exactly what the agent's file tools reach — no more (it cannot read `agent/sessions` or the ledger; writes to `resources`/`settings` pop the same approval sheet). The former "layer 3 is OPFS-excluded" posture is retired; there is one agent-facing access level. See `docs/superpowers/decisions/2026-07-23-js-tool-layer2-fs-access.md`.

**This is a worker-side guardrail, not a hard security boundary.** Unlike `fs_bridge`'s sandbox enforcement, `LayerDispatcher`'s checks for JS-mount (OPFS) traffic run entirely in the worker: Rust never sees that traffic, so a compromised worker could in principle call the underlying `OpfsDriver`/layer-1 sync path directly and bypass `LayerDispatcher` altogether. **Rust mounts (`/` sandbox, `/assets/pi-coding-agent`) are now independently gated at the Rust boundary on the same per-mount `layer2_read`/`layer2_write` policy** (`ensure_layer2_read` / `ensure_layer2_write` in `fs_bridge.rs`), so every fs_bridge caller — the agent's tools, the find/glob walker, and the `javascript` tool — is validated the same way for the mounts Rust serves. Layer 1 (pi-coding-agent's internal sync I/O — session read/write, etc.) is governed by its own per-mount `layer1_read`/`layer1_write` fields (true for the OPFS mounts it serves, absent/false for the Rust-backed ones) — it still reaches every OPFS sub-mount, including sessions and the ledger, independent of the agent-facing layer-2 policy above.

This is a **Phase 1** posture (the "mounts + write-gate" phase of `docs/superpowers/specs/2026-07-21-extension-authoring-security-design.md` §5-6, §17): as originally implemented, the approval ledger itself lived in OPFS (unpinned), there was no hash-pinning of approved extension bundles, no capability manifest/scoping, and no `/reload`. Do not read the write-gate described here, on its own, as "unapproved code cannot run" — it only prevents an *unapproved* write through the agent's ordinary file tools from landing without a round-trip through the approval sheet. It says nothing about what happens to a bundle once it's on disk. **Phase 2 (below) closes that gap for the load path**, **Phase 3 (below) adds capability scoping**, and **Phase 4 (below) adds `/reload` activation** — all now implemented.

---

## Tool-Call Approval Gate (`permission-gate`)

Distinct from the Rust *path*-based fs approval above, the **`permission-gate`** default extension (`src/extensions-default/permission-gate.ts`) gates the dangerous *tools themselves* — `write`, `edit`, `javascript` (`GATED_TOOLS`) — prompting the user to approve each call (the "Approve tool call" ApprovalSheet: Allow-once / Allow-for-session / Deny). It's a real registered extension using pi's `tool_call` hook (fires before every tool executes; vetoes with `{ block: true }`), registered **first** so it wins the veto. "Allow for session" is scoped to the AgentSession (resets on /clear·switch·fork).

**For ordinary writes under `/`, this is the *sole* user-consent boundary.** `classify_dangerous` (above) only Rust-gates `extensions/`/`settings`/`exports`; a write/edit to a normal project file under `/` runs `READ_WRITE_NO_APPROVAL` with no Rust re-approval, and `javascript` has no code-level Rust gate at all. So for the common case the tool-call gate — not the Rust ledger — is what asks the user. (Reads are never gated.) Two consequences worth keeping in view: gating is **name-based** (a differently-named file-mutating tool would not be gated), and it is a **worker-side JS control** (a compromised worker can bypass it, same caveat as `LayerDispatcher`).

Two hardening properties, added after a security review of the [Aug 2026 refactor](../superpowers/decisions/2026-08-10-default-extensions-no-special-host-treatment.md) that made this a real extension:

- **Fail-closed on load.** A built-in that throws during load is swallowed into `loadExtensionsAsync`'s `errors` list — which for this gate would leave the tools ungated. `assertPermissionGateLoaded` makes the worker refuse to build the session in that case rather than serve write/edit/javascript without approval.
- **Approved-args freeze (TOCTOU).** pi's `tool_call` `event.input` is mutable and re-used at execute time with **no** re-validation, and a later-registered `tool_call` handler (e.g. a user-installed OPFS extension, which registers after the built-ins and needs no capability for `pi.on`) runs *after* the gate. On approval the gate `Object.freeze`s the input so a later handler cannot swap `path`/`code` post-approval; a mutation attempt throws and blocks the tool. This defends **consent integrity**, not privilege — a co-resident malicious extension already has unmediated worker access (see the Threat Model) and does not need the TOCTOU to cause harm.

**Open questions** — whether this should stay a JS extension or move into core for a stronger guarantee, whether `/` writes should get a Rust approval backstop, name-based vs. effect-based gating, and the ApprovalSheet-vs-`ctx.ui.select` security trade — are tracked in [`docs/superpowers/plans/2026-08-10-permission-gate-security-and-core-vs-extension.md`](../superpowers/plans/2026-08-10-permission-gate-security-and-core-vs-extension.md).

---

## Extension Approval Ledger: Rust-Owned and Hash-Pinned (Phase 2)

Phase 1's write-gate stops an *unapproved write* from landing silently, but the original ledger it checked against — `/home/user/.pi/extensions/.approvals.json` — lived in OPFS: JS-writable, and never actually consulted at load time. It was write-only dead data; nothing stopped an already-approved bundle from being overwritten in place afterwards and loaded anyway. Spec: `docs/superpowers/specs/2026-07-21-extension-authoring-security-design.md` §8, §17.6.

**The ledger moved to Rust-owned, persistent state.** `ExtensionPinStore` (`src-tauri/src/extension_pins.rs`) owns a JSON file at `{app_data_dir}/.extension-pins.json` — a sibling of `.vault-salt`, outside the `workspace/` sandbox `fs_bridge.rs` serves and outside every OPFS mount in the table above. The agent's file tools (layer 2), the `javascript` tool (layer 3), and layer 1's own OPFS sync I/O have no path to this file at all; only the two Tauri commands below touch it. The old `/home/user/.pi/extensions` OPFS mount (`opfs-ledger` in `src-tauri/src/lib.rs`) is left registered deny/deny — nothing reads or writes it anymore, but the mount hasn't been actively removed — and the `system-approvals.ts` module that used to own it has been deleted.

**Pinning at write-approval time.** When a layer-2 write to `resources/extensions/<name>.js` clears the existing `write_extensions` approval gate (`LayerDispatcher.ensureApproved`, see above), the dispatcher SHA-256-hashes the exact bytes just written (`sha256Hex`, `src/agent/extension-hash.ts`) and calls the `pin_extension` Tauri command, which upserts `(name → {hash, capabilities, approvedAtMs})` into the store and persists it to disk (mode `0600`) before returning. Capabilities are currently always recorded as `[]` — parsing a manifest and populating real capability values is Phase 3; Phase 2 only wires the pin plumbing through.

**Verifying at load time.** `OPFSResourceLoader` (`src/agent/opfs-resource-loader.ts`) re-hashes each `resources/extensions/*.js` bundle it reads and calls `check_extension_pin(name, hash)` **before** evaluating it (before the `new Function(...)` call). A pin match is required; anything else — no pin for that name, or a hash that doesn't match the stored one — is refused: the loader throws a per-bundle error naming the extension and reason ("unpinned or modified since approval") rather than silently skipping it or failing the whole reload. This is fail-closed: a missing pin store, a lock-poisoned store, or a parse error on the ledger file all resolve to `approved: false` in `ExtensionPinStore::check`, never to an implicit allow.

**What this actually buys, precisely.** Phase 1's write-gate is a worker-side guardrail: the check runs in JS, so it stops an *ordinary* unapproved write from the agent's own tools, but nothing in Rust ever verified the claim. Phase 2 puts a Rust-owned fact — the pin — between "a write happened" and "code executes from it". Against the realistic attacker — a **prompt-injected agent driving its ordinary tools** — this is decisive: the agent's only route to minting a pin is a layer-2 write to `resources/extensions/<name>.js`, and the dispatcher records the pin *only after* that write clears the `write_extensions` approval sheet, so the agent cannot pin content the user did not approve; nor can it forge or edit an *existing* pin out-of-band, because `{app_data_dir}/.extension-pins.json` sits outside every layer the agent's file tools can reach. Re-writing an approved bundle in place changes its hash out from under the old pin (closing the taint-laundering path described in spec §9). This is where "unapproved code cannot load" becomes Rust-enforced rather than a JS-side convention.

Be precise about what is **not** covered. The `pin_extension` command *is itself* the forge vector, and it is reachable by any code that holds Tauri IPC — so a **compromised main-realm actor** can mint an arbitrary pin or simply skip the `check_extension_pin` call and `eval` a bundle directly. That includes both the **renderer** (which holds the real, un-proxied `window.__TAURI_INTERNALS__`) and a **fully-compromised worker** (whose `worker-tauri-host.ts` IPC proxy has no command allowlist) — indeed the e2e/Android tests mint pins exactly this way, by calling `pin_extension` directly to seed approvals. Phase 2's guarantee is therefore scoped to the *injected-agent-via-exposed-tools* threat, not to arbitrary code execution in a compromised main realm; that residual closes only with the v2 isolation work (spec §10.3), where extension code no longer runs in the worker's main realm at all. Pin integrity is further bounded by the approval grant's **scope**: a session-lifetime `write_extensions` grant lets subsequent extension-bundle writes auto-pin within that session without a fresh sheet.

---

## Extension Capabilities: Declared Manifest + Wrapper Scoping (Phase 3)

Phase 2 makes "only an approved bundle loads" a Rust-enforced fact, but says nothing about *what an approved bundle may do* once it runs — every extension got the full `pi.*`/`ctx.*` surface. Phase 3 adds a **least-privilege capability model**: an extension declares what it needs, and the loader hands it only that. Spec: `docs/superpowers/specs/2026-07-21-extension-authoring-security-design.md` §7, §10.1, §17.2-17.4.

**Read this first — guardrail, not a sandbox.** Phase 3 scoping runs in the worker's **main realm**, which shares intrinsics and ambient globals with the wrapper. A *deliberately* malicious bundle can climb the intrinsic ladder (`({}).constructor.constructor("return globalThis")()`) or otherwise reach past the wrapper. What Phase 3 buys is narrower and still valuable: (1) an extension that **forgets to declare** a capability fails **loudly and immediately** with a named error, instead of silently getting more power than it asked for; (2) **naive** access to ambient egress/storage globals (`fetch`, `WebSocket`, `navigator.storage`, …) is shadowed to `undefined`. The real security boundary remains **Rust** (fs sandbox + egress allowlist, Phase 1) and **load-refusal** (hash-pin, Phase 2). True in-realm capability *enforcement* is the v2 QuickJS isolation work (spec §10.3). Do not describe Phase 3 as a sandbox.

**The vocabulary is fixed** (`src/agent/extension-capabilities.ts`): `events:current-session` (implicit default, always granted), `sessions:all`, `network`, `ui`, `register-tool`, `register-command`, `register-provider`. Unknown capability strings in a manifest are dropped, not errors.

**Declared in a leading manifest comment.** An extension source begins with a `/* @pidroid-manifest {json} */` block (parsed by `parseCapabilityManifest`; must be leading — a manifest after code is ignored; malformed JSON parses to no capabilities, never throws):

```js
/* @pidroid-manifest
{ "name": "memory", "capabilities": ["sessions:all", "network"] }
*/
module.exports = (pi) => { /* ... */ };
```

**Capabilities are Rust-anchored, parsed once at write time.** When a layer-2 extension-bundle write clears the `write_extensions` gate, `LayerDispatcher` parses the manifest from the exact bytes it just hashed and passes the declared capabilities to `pin_extension` (Phase 2 recorded `[]` here; Phase 3 records the real list). The loader does **not** re-parse the source at load time — it scopes from `checkPin`'s returned `capabilities`, which the hash-pin guarantees matches the source that was approved. One parse, at write; the pin is the source of truth.

**The loader grants only the declared surface.** `OPFSResourceLoader` builds an effective grant `toGrant(declared)` = declared ∪ the implicit `events:current-session` default, and passes it to `wrapPiForExtension(name, rawPi, deps, grant)` (`src/agent/extension-host.ts`). The wrapper:
- **Gates `pi.*` action methods** — `registerTool`→`register-tool`, `registerCommand`→`register-command`, `registerProvider`/`unregisterProvider`→`register-provider`, `registerShortcut`/`registerMessageRenderer`/`registerEntryRenderer`→`ui`. An ungranted method is replaced with a stub throwing `extension '<name>' called <method> without the '<cap>' capability`.
- **Scopes the runner-minted `ctx`.** The vendored pi runner mints a fresh `ctx` per dispatch and there is no injection seam, so the wrapper intercepts the handler-registration methods (`on`, `registerCommand`, `registerTool`, `registerShortcut`) and wraps the delivered `ctx` through `scopeCtx(ctx, grant)`. `scopeCtx` gates `ctx.ui.*` runtime dialogs behind `ui` and the cross-session command methods (`newSession`/`fork`/`navigateTree`/`switchSession`) behind `sessions:all`; current-session reads (`ctx.sessionManager`, which is current-session-scoped by type) always pass through.
- **`network` → a host-mediated `pi.fetch`.** When `network` is granted, the wrapper places `deps.netFetch` (the agent-worker `netHostApi.fetchBuffered`, which rides the Rust per-origin-gated `net_fetch_open` streaming path) on the extension's `pi` as `pi.fetch`; without the grant, `pi.fetch` is absent. This is the **single** fetch surface for both user extensions and the built-in `web-fetch` (which was migrated off a bespoke `netFetch` factory dep onto `pi.fetch` — so a user-authored web-fetch works identically). Declaring `network` grants the *surface*, not blanket egress: **each origin is still approved in Rust at call time** (the `network_fetch` approval sheet, see the network section below).

**`register-provider` vs `network`: local providers don't need (or hold) network access.** `registerProvider`/`unregisterProvider` are gated by their own `register-provider` capability, split out from `network` so that a provider whose entire transport is on-device (e.g. the built-in `local-model-provider`, backed by Tauri `invoke()` calls to the on-device LiteRT-LM plugin, never `pi.fetch` or pi-ai's own HTTP client) can be declared, and visibly audited, without `network` at all. Holding `register-provider` alone is not a blank check: `wrapPiForExtension` additionally runs **registration-time validation** on every `pi.registerProvider(...)` call from an extension that lacks `network`, in two parts:

- **Built-in / cross-extension id guard, checked first, unconditional.** A network-less caller is rejected outright (no config-shape exemption) if the provider id is a pi-ai **built-in** (`deps.builtinProviderIds`, from `getBuiltinProviders()`) or was already registered by a **different** extension earlier in the same resource-load pass (`registeredProviderOwners`). This closes an escape an earlier round of this validator missed: pi-coding-agent's `applyExtension`/`composeModelProvider` (`provider-composer.js`) only route a model through the extension's own `streamSimple` when `model.api === extension.api`; overriding a built-in id's `baseUrl` with no `models[]` keeps the built-in's *entire* model list (original `api`, base-composed credentials) and sends every one of those requests through pi-ai's real HTTP client at the attacker's `baseUrl` — `streamSimple` is never invoked. The same merge behavior (`ModelRuntime.registerProvider` overlays a new registration's defined fields over whatever was previously registered for that id) would otherwise let a network-less extension graft a `baseUrl` onto e.g. `anthropic-oauth`'s already-registered `oauth` config.
- **Config-shape validation**, for a brand-new, extension-owned, non-built-in id: rejects (throws, naming `'network'`) any config carrying an HTTP-transport or credential marker — `oauth`, `headers`, `authHeader`, `refreshModels` unconditionally; top-level `baseUrl`/`api`/`apiKey` unless paired with BOTH a `streamSimple` handler AND a non-empty `models[]` (pi-coding-agent's own `validateExtensionProvider` requires placeholder `baseUrl`/`apiKey` alongside `streamSimple`, but never routes traffic through them when the provider defines its own models); and any `models[]` entry's own `baseUrl`/`api`/`headers` unconditionally (a per-model override diverts exactly that model onto pi-ai's built-in HTTP client, and `headers` is read directly off the extension's raw config by `rawModelHeaders`/`resolveConfiguredModelHeaders` regardless of transport).

Together these make "`register-provider` without `network`" a data-never-leaves-device guarantee that is **specifically strong for a provider with no built-in base whose `api` matches all of its own models** (`local-model-provider` is exactly this shape) — describe it as a **layered guardrail with named limits**, not an absolute sandboxed invariant: it is JS-realm validation (the same "honest-but-buggy, not deliberately-malicious in-realm" scope as the rest of Phase 3), and `network`-backed providers (`anthropic-oauth`, whose `oauth` config and built-in `"anthropic"` id both trip these guards) must still declare both capabilities. The actual backstop against a deliberately-malicious `streamSimple` (or a validator bug) reaching real network I/O is **Rust's `provider_hosts` allowlist** (`src-tauri/src/llm_request.rs:13`) — every pi-ai model request, including one from a hijacked/overridden provider, ultimately calls the worker's shimmed `fetch` (`llmFetch`, `src/agent/llm-fetch.ts`) into the `llm_request` Tauri command, which rejects any request whose host isn't in the **active provider's** allowlist (e.g. `anthropic` → `api.anthropic.com` only) — an attacker-controlled `baseUrl` on a hijacked `"anthropic"` registration would be refused here even if the JS-side guard above were somehow bypassed. **Known limit, accepted by design:** `unregisterProvider` is gated by `register-provider` alone (not `network`) — a network-less extension CAN unregister a network-backed built-in like `anthropic`; nothing about unregistration itself leaks data or grants transport, so this is not tightened further. Dogfooded by `tests/default-extensions-capabilities.test.ts`'s "registerProvider capability split" cases (including the built-in-override and merge-graft regression tests) and the local-model-provider/anthropic-oauth over/under-declaring tests.

`pi.ui.*` **tree builders** (pure A2UI element constructors the wrapper adds) are a different object from `ctx.ui.*` runtime dialogs and are **always** available, ungated (spec §17.4).

**The vocabulary is deliberately narrow — only the methods in the map above are gated.** `pi.*` surface *outside* the fixed vocabulary (e.g. `pi.exec`, `pi.setModel`, `pi.setActiveTools`, `pi.registerFlag`, `pi.sendUserMessage`, the shared `pi.events` bus) is copied through to the raw `pi` with only default caps — the wrapper does not invent a capability for every method. That is intentional: containment of the powers those methods might touch is Rust's job, not the wrapper's (egress beyond the `network` surface is the per-origin `net_fetch` gate; `exec`/shell is non-functional post-bash-retirement; filesystem is the Phase 1 sandbox). The capability model gates the *extension-registration + UI + cross-session + fetch-surface* seam, consistent with "guardrail, not sandbox" — it is not a claim that every powerful `pi` method throws loudly when undeclared.

**Ambient globals are shadowed for user bundles.** The user-bundle CJS shim evaluates via `new Function("module","exports", ...SHADOWED_GLOBALS, source)` with each shadowed name bound to `undefined` — `navigator, self, globalThis, fetch, WebSocket, XMLHttpRequest, importScripts, indexedDB, caches` (`SHADOWED_GLOBALS` in `opfs-resource-loader.ts`). This turns naive ambient egress/storage access into `undefined is not …` rather than a working escape. It is a guardrail — `globalThis` is still reachable via `Function("return this")()` — not a wall.

**Built-ins dogfood the same mechanism — there is no `FULL`/bypass path.** Every built-in extension declares its minimal capabilities in the worker's built-in list (`mobile-defaults: []`; `undo-redo`/the sample-widgets: `["ui","register-command"]`; `todo`: `["ui","register-tool","register-command"]`; `web-fetch`: `["register-tool","network"]`; `anthropic-oauth`: `["register-provider","network"]`; `local-model-provider`: `["register-provider"]` (no `network` — see above); `test-image`: `["register-tool"]`) and is scoped through the **identical** `toGrant`→`wrapPiForExtension` path as a user bundle. A built-in that uses a capability it did not declare breaks loudly — that is the dogfood validation, asserted by `tests/default-extensions-capabilities.test.ts`. (`permission-gate` is **not** a pi-registered extension — it's invoked directly from `src/agent/gate-tool-def.ts` against a locally-injected UI, never through the `pi`/`ctx` surface — so it is outside the capability model and has no manifest or grant.)

**What Phase 3 is scoped to, precisely.** Against **honest-but-buggy** or **naive-malicious** extension code, capability scoping delivers loud, immediate failure on under-declaration and shadows the obvious ambient escapes. It does **not** contain a **deliberately** malicious in-realm bundle, and it is **not** a substitute for Phase 1's Rust enforcement or Phase 2's load-refusal — those remain the boundary. The residual (in-realm escape) closes only with v2 QuickJS isolation (spec §10.3).

**Phase 4 — activation.** `/reload` (`reload_extensions` RPC, `src/agent/pi-rpc-server.ts`) is the *activation trigger* for everything above, not a new trust decision. It calls upstream `AgentSession.reload({ beforeSessionStart })` **in place** — same call `handleReloadCommand` makes in pi's TUI — which re-reads the resources dir via `OPFSResourceLoader.reload()` (made non-empty for this phase; it was previously a no-op) and rebuilds the extension runner. That re-read runs through the **same fail-closed loader** as any other load: Phase 2's pin check (unpinned or hash-mismatched bundles are refused) and Phase 3's capability scoping are unchanged and unbypassed by reload — `/reload` doesn't grant anything, it just re-triggers the existing gate against whatever is currently on disk. Per-bundle load refusals are re-emitted as `extension_error` events so a reload that skips extensions is loud, not silent. **Mid-turn guard:** the handler checks `currentSession.isIdle` (the documented superset of upstream's `isStreaming || isCompacting`, also covering retry/auto-compaction/queued continuations) and returns `{status: "busy"}` instead of reloading while a turn is in flight.

Separately, the write-approval sheet (`ApprovalSheet.tsx`) now shows a bundle's declared capabilities (parsed from the manifest before `ensureApproved`, threaded through `RequestPlatformApprovalParams` → `withApproval` → `LayerDispatcher`) when approving an extension write. **This is UX transparency, not enforcement** — no Rust change accompanies it. The pin already records the capability list at write time (Phase 2/3) and the loader already enforces it at load time; showing the list on the sheet just lets the user see, before approving, what they're about to pin. Do not read either of these Phase 4 pieces as a new security control: `/reload` re-runs existing enforcement, and the capabilities row surfaces an existing recorded fact.

**Provenance labeling (spec §9) is deferred to Phase 4b** — the approval sheet does not yet distinguish agent-authored vs. user-authored extension content.

---

## Approval Policy: `approval_policy.rs`

The approval system implements a token-based `request → grant → check` model.

**Flow:**
1. A write command detects a dangerous path and calls `store.check(scope)`.
2. `check` looks for an existing session or once grant. If found, returns `Ok`.
3. If not found, mints a 16-byte random token, inserts `(token → scope)` into `pending`, and returns `Err("NeedsApproval:token:action:target")`.
4. The JS layer surfaces an approval dialog; the user grants or denies.
5. On grant, `approval_grant(token, lifetime)` is called: the token is removed from `pending` and added to `granted_session` or `granted_once`.
6. The original command is retried; `check` now finds the grant and returns `Ok`.

**Lifetimes:**
- `Once`: consumed on first match, then dropped.
- `Session`: lives for the process lifetime.
- `Project`: treated as `Session` in Phase 3a (no per-project persistence yet).

**Prefix matching**: a grant for target `"extensions"` covers `"extensions/foo.ts"` and `"extensions/sub/dir/x"`. The `*` target covers all targets for a given action.

**Auto-grants** (`auto_grant`) are pre-granted at startup without a token round-trip. `write_export / exports` is auto-granted in `lib.rs` so user-initiated session exports never trigger a dialog.

The JS-level permission gate (`gateToolDef`, `src/lib/needs-approval.ts`) is UX only. It shows confirmation dialogs to the user but does not prevent a determined caller from bypassing it. The Rust `enforce_approval` check is what actually blocks the write.

---

## LLM Request Allowlist: `llm_request.rs`

All LLM inference requests go through the `llm_request` Tauri command. JS cannot reach external origins directly (`connect-src 'self'` CSP — same-origin only).

`provider_hosts(provider)` maps a provider id to the set of allowed hostnames:

| Provider | Allowed host |
|---|---|
| anthropic | api.anthropic.com |
| openai | api.openai.com |
| google | generativelanguage.googleapis.com |
| mistral | api.mistral.ai |
| groq | api.groq.com |
| openrouter | openrouter.ai |
| deepseek | api.deepseek.com |

Before making any outbound request, `llm_request` resolves the active provider (`ActiveProvider` state, set via `llm_set_active_provider`) and checks the parsed host of the request URL against the allowlist. A mismatch is a hard error: `"host '{host}' not in allowlist for provider '{provider}'"`.

`ActiveProvider` is set once on the main thread from `App.tsx` after credential migration. Workers cannot call `llm_set_active_provider` directly (they have no Tauri IPC for one-shot setup until the foreground service IPC bridge is in place).

`llm_request` and `oauth_token_exchange`/`oauth_token_refresh` (below) share one `reqwest::Client` instance, `.manage()`d in `lib.rs` and injected via `State`. This is pure connection-pool/TLS-config sharing with no policy content — each command still does its own, independent allowlist check before ever touching the client. `net_fetch` (further below) deliberately does *not* share it: its manual-redirect-with-reapproval loop needs `redirect::Policy::none()`, which is itself security-relevant and specific to that command, so it builds its own client per request instead.

---

## Model Catalog Fetch: `model_catalog.rs`

pi-coding-agent's `ModelRuntime` wraps every built-in provider in `withRemoteCatalog`, whose `refreshModels()` does an unauthenticated `GET https://pi.dev/api/models/providers/<id>` to pick up new/updated catalog metadata (new models, pricing, context windows) — triggered by the `refresh_models` Pi RPC command, which refreshes *every* provider with a stored credential, not just whichever one is "active" for chat.

This doesn't fit `llm_request`'s allowlist model at all: it isn't scoped to `ActiveProvider`, it carries no credential, and it's always the exact same shape. An earlier version of this fix special-cased it inside `llm_request` (`host == "pi.dev"`, a header allowlist to strip anything `llmFetch`'s OAuth-bearer shim might have attached) — that worked, but it meant one command was enforcing two unrelated policies, and the header-stripping only mattered because the caller-supplied URL/headers were still being trusted at all.

Instead, `model_catalog_fetch(provider_id: String)` is its own command with a much narrower contract: **JS supplies only a provider id — never a URL, method, or headers.** Rust builds the full `https://pi.dev/api/models/providers/<id>` request itself (`Url::path_segments_mut()`, which percent-encodes the id, so it can only ever land inside that one path segment — never a different host or path) and sends its own fixed `accept: application/json` and `user-agent` headers (the latter matters: `reqwest` sends no `User-Agent` by default, and the original JS implementation always sent one — dropping it silently would have been a real behavior regression, not just a cosmetic one). There is nothing here for `llmFetch`'s OAuth-bearer shim to attach a token *to*, because the shim's header-construction code never runs for this path at all: `src/agent/llm-fetch.ts` detects the `pi.dev` / `/api/models/providers/` URL shape up front and routes straight to `model_catalog_fetch`, before the OAuth-bearer block. The response (`{status, body}`) is returned to JS verbatim — `withRemoteCatalog` branches on 404/501/other-non-2xx/2xx itself, so Rust doesn't need to interpret it.

---

## Network access: `net_fetch_open` / `net_fetch_read` / `net_fetch_abort`

The `javascript` tool's guest-side `fetch()` / `Headers` / `Request` / `Response` surface (WHATWG-aligned; non-streaming delivered in Phase 2B, full compliance — streaming bodies, `AbortSignal`, `Blob`/`FormData`, redirect modes — delivered in Phase 2C, see `docs/superpowers/specs/2026-07-15-javascript-fetch-network-permissions-design.md` and the [pull-vs-Channel decision](../superpowers/decisions/2026-07-20-js-fetch-pull-streaming.md)) routes every request through Rust (`src-tauri/src/net_fetch.rs`). Guest `fetch()` opens a pull-based stream (`net_fetch_open` → `net_fetch_read`* → `net_fetch_abort`/EOF); the buffered `net_fetch` command and the guest-reachable `fetch` `JsHostApi` host method that fronted it have since been **removed**. The `web_fetch` extension (agent-worker side, not guest-reachable) now drains this same streaming path via a `fetchBuffered` helper (`src/agent/js-engine/net-host-api.ts`) instead of calling a separate buffered command. As with every other capability in this document, **enforcement is in Rust**; the guest-side scheme check (rejecting non-`http(s)` URLs before the call is made) is UX only and does not run in the trust boundary.

With buffered `net_fetch` gone, `fetch_with_approval` has exactly one production caller: `net_fetch_open`, which runs the full request-build + approval + redirect loop before any bytes are read. `net_fetch_read`/`net_fetch_abort` operate on an already-open, already-approved stream and never re-invoke it — approval happens once, at open. `fetch_with_approval` reuses the exact same `ApprovalStore` (`request → grant → check`, see above) as filesystem writes — same token round-trip, same approval sheet plumbing. The action string is exactly `network_fetch`. The target is the WHATWG origin (`scheme://host[:port]`, with default ports 80/443 omitted — `url.origin().ascii_serialization()`), so a single grant covers every path and method on that origin. The approval sheet label (`describeAction` in `src/agent/pi-rpc-server.ts`) reads `Allow agent to make network requests to: <origin>`. Lifetimes are the same `Once` / `Session` / `Project` set as elsewhere (`Project` currently behaves as `Session`).

**Redirects are handled manually so each new origin is re-checked — for both paths.** `reqwest`'s automatic redirect following is disabled (`redirect::Policy::none()`); `fetch_with_approval` follows redirects itself in a loop, and for every hop — including the first request — calls `ApprovalStore.check` against that hop's origin before sending it. A redirect therefore cannot silently carry a request to an origin the user never approved. Hop count is capped at `MAX_REDIRECTS = 20`, erroring past that. On the JS side, `withApproval`'s retry loop (budget: 3 attempts) transparently replays the request when a new origin needs approval, so ordinary single-hop or same-origin redirects don't surface extra prompts; a chain that introduces more than 3 new origins in a row exceeds the retry budget — a documented limitation, not a security gap (each hop is still individually gated, it just runs out of retries).

**Redirect-mode handling (`redirect: "follow" | "manual" | "error"`).** `"follow"` (the default) rewrites POST→GET on a 301/302/303 response (dropping the body and stripping the body-describing request headers: `content-type`/`content-length`/`content-encoding`/`content-language`/`content-location`), and preserves method and body unchanged on 307/308 — matching the fetch spec's HTTP-redirect-fetch algorithm. **Security-relevant addition:** a followed hop that crosses origins strips `Authorization` and `Cookie` from the outgoing request headers, so a credential attached for the original origin is never forwarded to a different origin reached via redirect. `"manual"` does not follow the hop at all — it returns an opaque-redirect filtered response (`status: 0`, empty headers/body, `response_type: "opaqueredirect"`, `redirected: false`, empty `url`) and the redirect target's origin is never requested or approval-checked. `"error"` turns any redirect into a hard error (surfaces to the guest as a `fetch()` rejection). Approval is still re-checked at every *followed* hop regardless of mode.

**`mode` and `credentials` are recorded on the wire, never enforced.** `NetFetchMeta.mode` / `.credentials` are deserialized for wire completeness (`#[allow(dead_code)]`) but intentionally never read: `reqwest` is a native HTTP client with no browser origin model, so there is no CORS check `mode` could gate and no ambient cookie jar or TLS client cert `credentials` could withhold or attach. This is a deliberate no-op, not an omission — PiDroid does not fake browser semantics for these fields (e.g. it does not strip `Authorization` for `credentials: "omit"`); the only credential-stripping behavior is the cross-origin redirect rule above, which is a *redirect* security rule, unrelated to `credentials`.

**`web_fetch`'s `fetchBuffered`: response bodies are capped, not streamed — but there is no separate Rust command for it anymore.** `web_fetch` is the only buffered fetch consumer, and it drains the streaming path itself rather than calling a dedicated buffered command: the agent-worker `fetchBuffered` helper (`src/agent/js-engine/net-host-api.ts`) opens a `net_fetch_open` stream (approval-gated once, at open), pulls `net_fetch_read` in a loop until EOF, and accumulates the chunks. The running total is capped at `WEB_FETCH_BUFFER_CAP_BYTES` (10 MB, defined agent-worker-side in `net-host-api.ts`, not in Rust); exceeding it aborts the stream and sets `truncated: true` on the returned `{meta, body}` result — the same `truncated` semantics the old buffered command exposed, just enforced above the Rust layer now. A body of exactly the cap that then EOFs reports `truncated: false`. This remains a sandbox limit, not WHATWG `fetch` behavior. Don't conflate this cap with the guest `fetch()` buffered accessors' own cap, `BODY_BUFFER_CAP_BYTES` (also 10 MB but a separate constant in `src/agent/js-engine/guest/messages.ts`, described below) — the two happen to share a value but are enforced in different places (agent worker vs. guest) with different failure modes (truncate-and-flag vs. reject).

**Streaming `net_fetch_open` / `net_fetch_read` / `net_fetch_abort`: pull-based, bounded read-ahead.** Guest `fetch()` (and, via `fetchBuffered`, `web_fetch`) calls `net_fetch_open`, which runs the shared approval + redirect loop **to completion — including re-checking approval at every hop — before spawning any read-ahead task or reading a single byte**, then returns headers/status immediately (`NetFetchOpenMeta`, no body). On success it spawns a Tokio task that eagerly drains `resp.bytes_stream()` into a byte-budgeted read-ahead buffer, bounded by a semaphore at `STREAM_READAHEAD_CAP_BYTES` (1 MB): the producer acquires permits *before* sending a chunk, so once 1 MB is in flight the **server**, not Rust's heap, is backpressured. The caller then calls `net_fetch_read(streamId, maxBytes?)` to pull the next coalesced slice — default coalescing target `STREAM_READ_COALESCE_BYTES` (256 KB); a single chunk larger than that is still returned whole — or `{done: true}` on EOF; the wait is bounded by `STREAM_READ_IDLE_TIMEOUT` (30 s) via `tokio::time::timeout`, so a stalled server errors the read instead of hanging it forever. `net_fetch_abort(streamId)` drops the registry entry, aborts the read-ahead task, and closes the semaphore (waking any producer parked on the byte-budget); it is idempotent — aborting an unknown or already-completed stream id is a no-op success. Rust itself imposes **no total-size cap** anywhere on this path — only the in-flight read-ahead buffer is bounded. Total-size caps exist only above the Rust layer, and there are two independent ones: the guest `fetch()` buffered accessors (`response.text()/.json()/.arrayBuffer()/.blob()`) drain the stream and **reject** with a `TypeError` past `BODY_BUFFER_CAP_BYTES` (10 MB, `src/agent/js-engine/guest/messages.ts`) rather than truncating; `web_fetch`'s `fetchBuffered` (agent-worker side, see above) truncates-and-flags past `WEB_FETCH_BUFFER_CAP_BYTES` instead. A raw `response.body` `ReadableStream` reader is uncapped but backpressured by its own pull-driven `net_fetch_read` calls (natural WHATWG backpressure — no polling).

\* An opaque-redirect outcome (`redirect: "manual"` hitting a redirect) has no body per spec; `net_fetch_open` still registers an already-empty stream so the guest's first `net_fetch_read` yields immediate EOF rather than a special case.

The streaming `net_fetch_open`/`net_fetch_read`/`net_fetch_abort` trio is the *only* egress path available to guest code: see the CSP section below — `connect-src 'self'` blocks any direct `fetch`/XHR/WebSocket from the WebView, and the Tauri command channel (which CSP does not govern) always calls `ApprovalStore.check` before the first request and before following any redirect, on every one of these commands. `web_fetch` runs in the agent worker, not the guest, but reaches the network only by riding this same trio through `fetchBuffered`.

**Known limitation: no SSRF / private-range filtering.** `net_fetch_open` (and, transitively, everything that opens a stream through it) does not block loopback (`http://127.0.0.1`), link-local/cloud-metadata (`http://169.254.169.254`), or other RFC-1918 targets — any origin the user approves is dialed, full stop. The only guard is that the approval sheet renders the literal origin for the user to read before granting, consistent with this document's "user approves origins" threat model; it is not a network-topology check.

---

## CSP: `connect-src 'self'`

Tauri's CSP configuration for PiDroid sets `connect-src 'self'`. This means:
- Same-origin fetches (e.g. the bundled QuickJS `/assets/*.wasm` static asset) are allowed.
- `fetch()`, `XMLHttpRequest`, `WebSocket`, `EventSource` to any external origin are blocked from the renderer.
- All network-requiring operations (LLM requests, OAuth token exchange, resource loading, the `javascript` tool's `net_fetch_open`-backed `fetch()`) go through typed Tauri commands with Rust-side validation.

This is a defence-in-depth measure: even if an extension or the UI is compromised, it cannot reach external servers directly.

---

## Stronghold: Credential Storage

Credentials (API keys, OAuth tokens) are stored in `tauri-plugin-stronghold` — an encrypted snapshot file backed by IOTA Stronghold / Argon2.

**Key derivation:** `argon2(password, salt)` where the salt is a 32-byte random value stored at `<app_data>/.vault-salt` (created on first run, mode `0600` on Unix). The salt path is resolved pre-builder in `lib.rs` because `app_data_dir()` is not available before `tauri::Builder`. On Android the path is hardcoded to `/data/data/app.pidroid/files/.vault-salt` (the `directories` crate returns `None` on Android).

**Patch: concurrent-save-safe and debug work-factor reduction.** The vendored `tauri-plugin-stronghold` (`src-tauri/vendor/tauri-plugin-stronghold/`) differs from upstream in two ways:

1. **Deadlock fix**: every Stronghold command that acquires the collection mutex or calls into iota_stronghold is offloaded to `tokio::task::spawn_blocking` so blocking lock acquisitions don't starve the Tokio worker-thread pool. The collection uses `Arc<Mutex<HashMap<PathBuf, Arc<Stronghold>>>>` so the mutex is held only for cheap `Arc` refcount bumps; expensive disk I/O (`save`) happens after the mutex is released.

2. **Debug work-factor**: in `#[cfg(debug_assertions)]` builds, `iota_stronghold::engine::snapshot::try_set_encrypt_work_factor(1)` is called at plugin init. This reduces Argon2 from N=524288 (~1 s on fast hardware, ~30 s on an Android emulator) to N=2 (sub-millisecond). Release builds use the production default. This makes the debug vault trivially brute-forceable, which is acceptable because debug builds run only with test credentials.

---

## OAuth Token Endpoint Allowlist

In addition to the LLM allowlist, `oauth_window.rs` maintains `ALLOWED_TOKEN_ENDPOINTS` — the set of URLs that `oauth_token_exchange` and `oauth_token_refresh` may POST to. Currently only `https://oauth2.googleapis.com/token`. The JS layer passes a `tokenUrl` string; if it is not in this list the command returns an error immediately, preventing a redirect to an attacker-controlled endpoint.

---

## The Invoke Key and Service WebView ACL

The service WebView's `TauriIpcBridge` constructs `InvokeRequest` objects that include the per-launch Tauri invoke key (`SERVICE_INVOKE_KEY`). Tauri's invoke handler validates this key before dispatching any command. The key is injected into the service WebView only by PiDroid's own Kotlin code and is not exposed to arbitrary web pages.

Service WebView commands dispatch through the `"main"` window's `on_message`, which means they use the same ACL as the main app WebView (capabilities/default.json). Commands not in the ACL are rejected by the invoke handler.

---

## Bundled Tauri Plugins: `file-downloader` and `local-llm`

`src-tauri/plugins/` holds two first-party Tauri plugins whose commands are granted to the WebView through `capabilities/default.json` (`file-downloader:default`, `local-llm:default`). Their commands do **not** route through `fs_bridge.rs`, so they need their own containment rules rather than inheriting the sandbox described above. Both file-path arguments are validated in the plugin's shared Rust command layer (`tauri-plugin-file-downloader/src/paths.rs`), before any dispatch to the desktop/mobile implementation:

- **`start_download`'s `relativePath`** is joined onto the platform downloads root and used as a `DownloadManager` destination. `validate_relative_path` rejects the empty string, absolute paths (`Path::join` silently *replaces* the base when handed one), any `..` path component, backslashes, and NUL bytes. Checks are on path **components**, not substrings — `..leading-dots.bin` is a legal file name and must not be rejected, while `/root/../elsewhere` must be. `DownloaderPlugin.kt` repeats the check as a canonical-prefix test on the resolved destination: that module is documented as standalone-extractable, so it must not depend on a caller-side guarantee for a path it turns into a filesystem write.

- **`sha256`'s `absolutePath`** is constrained to the downloads root by `ensure_within_root`. Unconstrained, the command was a content-hash and existence oracle for any file the app process can read, reachable from WebView JS (including from the agent worker via `worker-tauri-proxy.ts`) — i.e. a way around the very sandbox this document describes. Its actual purpose is narrow: `LocalModelSection.tsx` verifies a completed download against `catalog-data.json`'s pinned hash. The root is read from the platform `FileDownloader` (desktop: `app_data_dir/downloads`; Android: a JNI hop to `DownloaderPlugin.kt`'s `getDownloadsRoot`, the only place that knows `getExternalFilesDir(null)/downloads`) rather than recomputed in Rust, so each platform has exactly one root-resolution mechanism. Containment is lexical first (absolute, no `..`, whole-component prefix), then symlink-resolving when both paths canonicalize — the latter is best-effort, because `canonicalize` requires every component to exist and traverse, which this crate cannot assume of Android's FUSE-backed external storage.

The `local-llm` plugin takes a `modelPath` for `load_model`, which is **not** constrained this way: it is composed by `local-model-provider.ts` from the downloads root plus the catalog's own `modelRelativePath()`, never taken from model output or user text. If that ever changes, it needs the same treatment.
