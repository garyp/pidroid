# PiDroid v2 Phase 1d (pidroid:* Modules and v1 Built-ins) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add the `pidroid:*` host modules (`db`, `model`, `surface`, `device`) with per-extension instances, the v1 built-in extensions (a2ui, fs-search, web-fetch, conversation-meta, user-instructions, attachments, device, plus the agent docs the owner added), and the plan 1c carry-overs: inline `render_ui` surfaces, tool views, Pin to Home, A2UI actions as turns, multiple conversations, faulted-task Retry, A2UI conformance fixtures and the conversation UX fixes.

**Architecture:**

- **Built-ins are bundled standard Pi Durable extensions** (spec §7.7, OD-21). Each lives in `runtime-js/src/builtins/<name>/` with an `index.ts` (`defineExtension`) and a `package.json` with the spec's `"pidroid"` key (OD-23). The Phase 2 loader does not exist yet, so `build.mjs` plays its part at build time: an esbuild plugin gives each built-in its **own instance** of every `pidroid:*` module, tagged with the extension's name (spec §7.2), and collects the built-ins' `pidroid.toolViews` into one JSON file that Rust embeds.
- **Rust is still the only boundary.** Each `pidroid:*` module is a thin JS wrapper over host functions (`sql_open {namespace}`, `model_check`, `surface_update`, `device_call`). Rust authorizes every call against grants (`db:<ns>`, `model:<provider>`, `surface:write`, `device:<op>`). The extension name in each call is used for audit only (spec §7.3 "No per-extension enforcement").
- **The UI stays a viewer.** New data (the conversation list, tool views, inline surfaces) reaches Flutter through `App` watches, as in 1c. Inline surfaces render from the transcript (`render_ui` details). Pins, actions, attachments and retries are UI→Rust calls that Rust checks, then hands to the runtime.

**Tech Stack:** Rust 1.97.0 core (1a–1c), new crates `jsonschema` and `flate2`, JS `html-to-text` (Global Constraints); runtime-js on Pi Durable 1.6.0, pi-ai 1.6.0, `@a2ui/agent` 0.2.1 with `@a2ui/web_core` 0.16.1 (already in the lockfile); Flutter 3.50.1, `a2ui_flutter` 0.5.0, `a2ui_core` 0.9.0; Kotlin 2.4.21 with Jetpack (`androidx.core` `FileProvider`, `androidx.activity` result contracts); runcloud CLI 0.2.232.

**Spec:** [`docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`](../specs/2026-11-24-pidroid-v2-architecture-design.md). Read §6.3, §7.2 (`pidroid:*`), §7.3 (capabilities, approvals, UI→core messages), §7.4 (Home surfaces, VFS), §7.6, §7.7, §7.9, §10, §11 Phase 1 and Appendix B.

**Inputs:**

- Plans [1a](2026-11-25-pidroid-v2-phase1a-core-foundation.md), [1b](2026-11-26-pidroid-v2-phase1b-android-host.md), [1c](2026-11-26-pidroid-v2-phase1c-flutter-shell.md) and their rulings ([1a](2026-11-26-pidroid-v2-phase1a-rulings.md), [1b](2026-11-26-pidroid-v2-phase1b-rulings.md), [1c](2026-11-27-pidroid-v2-phase1c-rulings.md)). The 1c "Carried into plan 1d" list is binding scope; 1a ruling R-b (`pidroid:db` moved here) and R-d (Ruling 9 `Intl` revisit) too.
- `CLAUDE.md`: no migration code, the dependency policy, runcloud CLI, API 36 emulator.
- The coordinator's research note on agent docs and A2UI prompts (`agent-docs-research.md`, 2026-11-27), whose exact names and wording are copied into Tasks 4 and 5.

## Scope decisions (made while writing this plan)

- **A2UI instructions are an on-demand skill, in Express** (owner, 2026-11-27). The system prompt only lists an `a2ui` skill. Its files are generated at build time by `@a2ui/agent`'s `SkillGenerator` from the pruned basic v1 catalog, split into smaller reference files, and read from `/resources/skills/a2ui/` when the agent wants to draw UI. `render_ui` takes one Express `<a2ui>` block (spec §7.6) (1d-R1).
- **The pruned catalog is one committed list**, `core/schema/a2ui/pruned.json`. `build.mjs` (skill and catalog JSON), Rust (pin and update validation) and the Flutter renderer test all read it. After the owner's 2026-11-27 decision it is empty (`{"components": [], "functions": []}`); the mechanism stays, so pruning something later is a one-line change (1d-R3).
- **`render_ui` calls are self-contained.** Each call creates its surfaces in full; a later call with the same `surfaceId` replaces it. The UI shows each surface at its latest call (1d-R2).
- **Surface writes from the runtime** change only the data of pinned surfaces, addressed by the A2UI `surfaceId` they were pinned from (spec §7.4: "`surface:write` is only for extensions refreshing pinned data").
- **The conversation list lives in `pidroid:db`** (the conversation-meta namespace), not in a Durable document: a plain table, simple to search, and a real consumer of `pidroid:db`. Titles are the first line of the first user message, cut to 60 characters (1d-R4).
- **Device v1 (minimal):** `share` (a VFS file or text, through a FileProvider `content://` URI), `intents.open` (an `http(s)` URL, behind `link:<origin>`, Task 15) and `notify.post` (title and text; tapping opens that conversation). Agent notifications have no custom action buttons; approval notifications stay as 1c built them. SAF folder grants exist since 1b. When the app is in the background, Android blocks activity starts, so `share` and `open` post a notification that the user taps instead (1d-R5).
- **Attachments and share-in** go through one Rust import into `/inbox/attachments/` and `/inbox/shared/`. Kotlin resizes images first. The runtime adds image blocks for images and a path line for other files.
- **No model picker** in the composer: v1 has one configured model (1d-R7).
- **Media and links in surfaces** (owner, 2026-11-27; Task 15): `Image`, `Video` and `AudioPlayer` load VFS paths and `http(s)` URLs only through Rust (fs grants; egress with `net:` grants, the SSRF filter and redirect checks), staged as local files in the app cache. Flutter never fetches. `openUrl` asks through the new `link:<origin>` capability. `DateTimeInput` is upstream's, picker included (1d-R3, 1d-R11).
- **No built-in brings untrusted JS into the runtime.** web-fetch brings untrusted *content* (prompt-injection text), not code; `render_ui` compiles data. The Phase 2 entry conditions (leases bound in Rust, an awake-time cap, and the rest) stay recorded and are not implemented here.
- **Bundled resources** (owner, 2026-11-27): one read-only mount, `/resources`, holds the adapted pi-coding-agent docs, examples, generated skills and the sources of the packages extensions import. It is built from the pinned `node_modules` at build time (Task 4).
- **Skills and mcp-http stay in Phase 2.** Only generated built-in skills (`a2ui`) are listed in 1d; user skills and codemode are documented as Phase 2.

## Global Constraints

Every task's requirements include this section. "(proposal)" marks a value this plan chose where the spec and earlier rulings are silent.

### Carried (still binding)

- **The Global Constraints of plans 1a, 1b and 1c apply unchanged**: exact pins; boundary encoding; host error codes; build Rust from `core/` (`cargo test -p pidroid-core` without hooks, never `--workspace`); no real API keys in tests (`test-key` against loopback mocks); no adb on run.cloud (runcloud CLI only, API 36); frb API without data enums or `u64`; agent content inside `AgentContentFrame`; trusted UI rules; `surfaces.db` is reserved from the facade.
- **No backwards compatibility and no migration code** (CLAUDE.md). A store whose layout changes bumps its version and refuses other versions with an error that says to delete the data directory. `surfaces.db` goes to version 2 (Task 3).
- **Dependencies follow CLAUDE.md.** Kotlin: Jetpack freely. Rust/Dart: widely used packages. Lesser-known ones need the owner first; see "Owner questions" at the end.
- **Keep it simple; no permission redesign** (O8). New capabilities reuse the 1a broker: `authorize(req, Some(ext), call)`.
- **Restore stays rarely used** (O12): nothing in this plan touches export or restore beyond the files list in Task 4.

### New dependencies

| Dependency | Version | Use |
|---|---|---|
| `jsonschema` (Rust) | latest 0.x on crates.io when Task 3 starts; record the exact pin in the commit | validates surface components against the pruned catalog's component schemas (Task 3) |
| `@a2ui/web_core` (JS) | 0.16.1, made a **direct** dependency (it is already in the lockfile through `@a2ui/agent`) | `basicCatalog` from `@a2ui/web_core/catalogs/basic/v1` (Task 3) |
| `flate2` (Rust) | latest 1.x on crates.io when Task 4 starts; record the pin | unpacks the embedded resources archive (Task 4) |
| `html-to-text` (JS) | 10.0.1 (MIT; published 2026-08-19) | web-fetch's HTML→text (Task 8). Checked 2026-11-27: bundles with esbuild `platform: "neutral"` with no Node imports (about 190 KB minified); it uses `atob` (with a `Buffer` fallback). `turndown` was rejected: it needs a DOM (`document`, through `@mixmark-io/domino`). |

### `pidroid:*` modules (spec §7.2, §7.7)

- **Names:** `pidroid:db`, `pidroid:model`, `pidroid:surface`, `pidroid:device`. Sources are in `runtime-js/src/pidroid/{db,model,surface,device}.ts`; each exports `bind(ext: string)`, which returns that extension's instance.
- **Per-extension instances:** the esbuild plugin (`runtime-js/build-plugin.mjs`, `pidroidModules({roots})`, used by `build.mjs` with root `src/builtins`) resolves `pidroid:<m>` imported from `<root>/<ext>/**` to a virtual module `export const { … } = bind("<ext>")` from `src/pidroid/<m>.ts`. Importing a `pidroid:*` module from anywhere else fails the build. `runtime-js/src/pidroid/modules.d.ts` declares each `module "pidroid:<m>"` for `tsc`.
- **Every `pidroid:*` host call** carries `ext` (the extension name) and, when made inside a tool call, `call` (that call's task id, from `callOf(context)`, ruling O9). Rust passes `ext` to `Broker::authorize` for audit and never enforces anything on it.
- **Extension names and versions** (each `package.json` has `"version": "1.0.0"`): `approvals`, `fs-tools`, `request-grant`, `a2ui`, `fs-search`, `web-fetch`, `conversation-meta`, `user-instructions`, `attachments`, `device`, `docs`.
- **Version stamp** (spec §7.6): `installBuiltin(registry, ext, version, extension)` wraps every tool of the extension so that its result `details` (and each `api.details()` update) is an object carrying `"_pidroid": {"ext": <name>, "ver": <version>}`. A tool whose details are not an object (or are absent) gets `{"value": <details>, "_pidroid": …}` (or only `_pidroid`).

### Caps (proposal)

| What | Cap | Over the cap |
|---|---|---|
| `pidroid:db` namespace | `^[a-z0-9_-]{1,64}$`, file `<data>/db/ext/<ns>.db`, quota 256 MiB (1a) | `BadHandle` |
| `model_check` request `maxTokens` | 1–4,096, default 1,024 | `invalid` |
| `surface_update` `value` JSON | 64 KiB; data after the update ≤ `MAX_SURFACE_BYTES` (256 KiB, 1c) | `LimitExceeded`, nothing changes |
| `render_ui` details (its wire messages) | 64 KiB (`MAX_UI_JSON`, 1c) | tool error `UI too large: …` |
| `notify.post` | title ≤ 100 chars, text ≤ 1,000 chars; 20 per rolling hour | `invalid` / `LimitExceeded` |
| `share` | a file ≤ 64 MiB under `/files`, `/workspace` or `/inbox`, or text ≤ 100 KB | `invalid` |
| `intents.open` / `openUrl` URL | ≤ 8 KiB; schemes `https`, `http` only | `invalid` |
| Staged media (Task 15) | image 16 MiB, video/audio 64 MiB; 4 stages at once; media cache 512 MiB, oldest evicted | placeholder |
| Attachment import | ≤ 64 MiB per file; ≤ 8 attachments per submission | `invalid` / `LimitExceeded` |
| Images sent to the model | longest side ≤ 2,000 px, ≤ 3.3 MB encoded (4.5 MB as base64, spec §5) | Kotlin re-encodes smaller; the runtime sends a path line instead |
| User instructions | 32 KiB (UTF-8) | `invalid` on save; the section cuts at 32 KiB |
| Conversation list pushed to Rust | 500 rows, title ≤ 200 bytes | more rows: `LimitExceeded`; titles cut |
| A2UI action from the UI | `name` ≤ 128 bytes; `context` a JSON object ≤ 16 KiB | `invalid` |
| `AgentContentFrame` height | `min(560 dp, 60 % of the screen height)`; taller content scrolls inside | — |

### Capabilities added or used (spec §7.3 table, unchanged defaults)

| Capability | Default | Used by |
|---|---|---|
| `db:<namespace>` | allow | `pidroid:db` |
| `model:<provider>` | allow for the configured provider | `pidroid:model` |
| `surface:write` | allow | `pidroid:surface`, `update_surface_data` |
| `device:share` | ask | `share` |
| `link:<origin>` | **ask (new; owner, 2026-11-27)**; grants Once, 1 h or Always per origin, like `net:` | `open_url` tool, surface `openUrl` (Task 15) |
| `device:intents.open` | ask | unused in 1d (`link:<origin>` covers http(s); other schemes Later) |
| `device:notify.post` | allow | `notify` |
| `net:<origin>` | ask | `web_fetch` |
| `fs:/resources:read` | **allow (new; owner-approved 2026-11-27, 1d-R6)** | bundled docs, examples, skills and package sources; any other `fs:/resources:*` is denied ("anything not in the table is denied") |

- **Card fields for `device`** (spec §7.3: approvals bind concrete parameters shown to the user): `op`, then `path`, `url`, `text` and `title` when present, each as its own field, with strings as-is and other values as compact JSON.

### Data directory additions

```text
<data>/db/ext/<namespace>.db     pidroid:db (exported with every db/**.db, 1a Task 17)
<data>/db/surfaces.db            version 2 (Task 3)
<data>/vfs/resources/            unpacked from the embedded archive when its digest changes; not exported (Task 4)
<data>/vfs/files/instructions.md the user's instructions (Task 6)
<data>/vfs/inbox/attachments/<stamp>/<name>, <data>/vfs/inbox/shared/<stamp>/<name>   imports (Task 11)
```

`<stamp>` is `yyyymmdd-hhmmss-<4 random hex>`, in local time.

### Tool views (spec §7.6)

- **Declared** in a built-in's `package.json` under `pidroid.toolViews`: `{ "<tool>": { "displayName": string, "icon": Icon, "summary": string, "components"?: A2uiComponent[] } }`.
- **Icon** is one of `file`, `search`, `web`, `share`, `open`, `bell`, `ui`, `tool`.
- **`summary`** is a pattern whose `{args.<key>}` and `{details.<key>}` placeholders take top-level string or number values. It renders as plain text cut to 120 characters, and a missing key renders as empty.
- **`components`** is a flat A2UI v1.0 component list with one `root`, bound to the data model `{ "args": …, "details": …, "output": string, "status": string }`.
- **`build.mjs`** writes them all to `runtime-js/dist/tool-views.json` as `{ "<ext>@<ver>": { "<tool>": view } }`. Rust embeds this file and validates every `components` list against the pruned catalog in a test (spec: "validated against the catalog at install time").
- **Lookup** for a row stamped `{ext, ver}`: that extension's view for the tool. Otherwise, the view any built-in declares for that tool name. A view declared by the tool's own extension wins. Otherwise, the 1c fallback row.

### Notices added (copy, exact)

| Kind | Title | Body |
|---|---|---|
| `TaskFaulted` | `Work stopped after repeated crashes` | `PiDroid stopped "{kind}" after it was cut off {restarts} times. Retry it, or dismiss.` |

## Review Focus

These conditions are implied by the spec but untested by the tasks as first drawn. Each now has a test in the task that owns the code.

1. **The model produces an enormous or malformed `render_ui` argument** (a 5 MB Express block, an unclosed `<a2ui>` tag, a component not in the catalog). The call ends with an error result the model can repair; nothing oversized reaches the transcript or the UI. *Task 5: `render_ui_too_large_is_error`, `render_ui_rejects_unknown_component`.*
2. **A shared or attached file has a hostile name** (`../../policy/policy.db`, an RTL override, 300 bytes of emoji, empty). It lands inside `/inbox/…` under a safe, bounded name, and never anywhere else. *Task 11: `import_sanitizes_names`.*
3. **`web_fetch` is redirected to another origin or to a private address.** The tool returns `CapabilityRequired: net:<other origin>` or `SsrfBlocked`, with no silent follow and no approval loop. *Task 8: `redirect_to_other_origin_is_refused`, `private_address_blocked`.*
4. **A data update that would push a pinned surface over its cap, or that uses a bad JSON Pointer.** It is refused and Home is unchanged. *Task 3: `surface_update_over_cap_refused`, `surface_update_bad_pointer_refused`.*
5. **The user switches conversations while a turn streams in the old one.** The feed never mixes entries of two conversations, and the old turn keeps running. *Task 10: `stale_push_after_switch_ignored`.*

---

## File structure

**`core/pidroid-core/src/`:**

| Path | Contents |
|---|---|
| `storage/mod.rs` | `sql_open {namespace}` (Task 1) |
| `agent.rs` | host fns `model_check`, `surface_update`, `device_call`, `ui_conversations`; the runtime calls for conversations, actions, attachments and retry; docs mount write (Tasks 2–12) |
| `a2ui.rs` | the pruned catalog, `validate_components`, `apply_pointer` (Task 3); tool views (Task 13) |
| `surfaces.rs` | version 2, `surface_key`, `conversation_id`, `update_data`, a change watch (Task 3) |
| `device.rs` | the `Device` trait, op validation, the rate cap, `RecordingDevice` (Task 9) |
| `resources.rs` | the embedded resources archive and `install_resources` (Task 4) |
| `broker/capability.rs`, `vfs/*` | `/resources` mount, device card fields (Tasks 4, 9) |
| `diag.rs`, `policy/mod.rs` | the `TaskFaulted` notice (Task 12) |
| `ui/app.rs`, `ui/conversation.rs`, `ui/api/{mod,types}.rs` | the new UI calls and watches |
| `jni/{mod,bridge}.rs` | `Device` over `HostBridge.deviceCall`; `importAttachment` (Tasks 9, 11) |

**`runtime-js/`:** `build.mjs` (plugin, tool views, A2UI artifacts); `src/pidroid/*.ts`; `src/builtins/<name>/{index.ts,package.json}` for each built-in; `src/builtins/install.ts`; `src/harness-adapter.ts`, `src/ui-feed.ts`, `src/entry.ts`; `agent-docs/**` and `scripts/resources.mjs` (Task 4).

**`core/schema/a2ui/`:** `pruned.json`, `fixtures/*.json` (Tasks 3, 4).

**`ui/lib/`:** `composer.dart`, `shell.dart`, `agent_frame.dart`, `conversation/{conversation_page,conversation_list_page,tool_row,tool_view,inline_surface,overlay}.dart`, `home/{home_page,surface_view}.dart`, `inbox/inbox_page.dart`, `trusted/notice_card.dart`, `settings/instructions_page.dart`, `gateway/*.dart`, `host.dart`.

**`ui/android/app/src/main/`:** `java/app/pidroid/device/DeviceProvider.kt`, `java/app/pidroid/Attachments.kt`, `HostBridge.kt`, `HostChannel.kt`, `MainActivity.kt`, `notify/ApprovalNotifier.kt`, `res/xml/file_paths.xml`, `AndroidManifest.xml`.

---

### Task 1: `pidroid:*` module plumbing, `pidroid:db`, built-in installation and the version stamp

**Files:**
- Create: `runtime-js/build-plugin.mjs`, `runtime-js/src/pidroid/db.ts`, `runtime-js/src/pidroid/modules.d.ts`, `runtime-js/src/builtins/install.ts`, `runtime-js/src/builtins/{approvals,fs-tools,request-grant}/package.json`, `runtime-js/test/pidroid-modules.test.mjs`
- Modify: `runtime-js/build.mjs` (the `pidroid:*` plugin), `runtime-js/src/storage.ts` (`hostSqliteDatabase` takes `{name} | {namespace, ext}`), `runtime-js/src/harness-adapter.ts` (install through `installBuiltin`; test export `debugToolDetails`), `runtime-js/src/entry.ts`, `core/pidroid-core/src/storage/mod.rs`, `core/pidroid-core/src/agent.rs` (the storage host gets the broker)
- Test: `core/pidroid-core/tests/pidroid_db.rs` (`[[test]]`, `required-features = ["test-hooks"]`), `tests/storage_facade.rs`

**Interfaces:**
- Consumes: `Broker::authorize`, `Capability::Db`, `SqliteHost` (1a), `callOf` (1a R7).
- Produces:

```ts
// src/pidroid/db.ts — "pidroid:db"
export function bind(ext: string): { open(context?: Context): Promise<SqliteDatabase> };  // namespace = ext
// src/builtins/install.ts
export function installBuiltin(registry: Registry, ext: string, version: string, extension: Extension): void;
export function stampDetails(details: unknown, ext: string, ver: string): JsonObject;     // the rule in Global Constraints
```

```rust
// storage/mod.rs: sql_open {name} as before, or {namespace, ext, call?}: authorizes db:<namespace>,
// then opens <data>/db/ext/<namespace>.db (quota 256 MiB); both name and namespace -> BadHandle
impl SqliteHost { pub fn with_broker(self, broker: Arc<Broker>) -> Self; }
```

- [ ] **Step 1: Write the failing tests.**
  - `pidroid-modules.test.mjs`:
    - `each_builtin_gets_its_own_instance`: bundle a two-extension fixture (`test/fixtures/builtins/{a,b}/index.ts`, each exporting the `ext` its `pidroid:db` instance was bound to; `bind` exposes it as `ext`) with `pidroidModules({roots: ["test/fixtures/builtins"]})`; `a` reports `ext: "a"`, `b` reports `ext: "b"`.
    - `import_outside_builtins_fails`: bundling `src/x.ts` that imports `pidroid:db` fails with a message naming the file.
    - `stamp_details_shapes`: `stampDetails({n:1},"e","1.0.0")` gives `{n:1,_pidroid:{ext:"e",ver:"1.0.0"}}`; `stampDetails("s",…)` gives `{value:"s",_pidroid:…}`; `stampDetails(undefined,…)` gives `{_pidroid:…}`.
  - `pidroid_db.rs`:
    - `namespace_opens_ext_file`: `debug_host_call("sql_open", {namespace:"notes", ext:"t"})` succeeds; `sql_exec` creates a table; `<data>/db/ext/notes.db` exists.
    - `namespace_denied_by_grant`: with a capability-wide deny grant on `db:notes`, `sql_open` rejects `CapabilityDenied`, and the audit has a row naming extension `t`.
    - `bad_namespace_refused`: `"../x"`, `"A"`, a 65-character name, and both `name` and `namespace` given: each rejects `BadHandle`.
    - `builtin_tools_are_stamped`: the tool-write fixture with an `fs:/files:write` always-grant; the `write` tool result's details (`debugToolDetails`, a new test export returning every tool result's `details`) carry `_pidroid: {ext: "fs-tools", ver: "1.0.0"}`.
  - `storage_facade.rs` `ext_names_not_openable_by_name`: `sql_open {name: "ext"}` and `{name: "notes.db"}` cannot reach `db/ext/notes.db` (the plain name opens `db/notes.db`).
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm test`, then `npm run build && cd ../core && cargo test -p pidroid-core --features test-hooks --test pidroid_db --test storage_facade`. Expected: FAIL.
- [ ] **Step 3: Implement it.** The plugin is an esbuild `onResolve` filter `^pidroid:` that maps the importer's path under `src/builtins/<ext>/` to namespace `pidroid-virtual` with `pluginData {ext, module}`, plus an `onLoad` that returns the one-line re-export. `installBuiltin` wraps `execute` and `api.details` of each tool with `stampDetails`, then calls `registry.install`. The three existing built-ins move to `installBuiltin` (`approvals` stays first). The storage host's `with_broker` runs the `db:` check before `open_locked_down`.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: per-extension pidroid:* modules, pidroid:db and the built-in version stamp"`.

### Task 2: `pidroid:model`

**Files:**
- Create: `runtime-js/src/pidroid/model.ts`, `core/pidroid-core/tests/pidroid_model.rs` (`[[test]]`, test-hooks)
- Modify: `core/pidroid-core/src/agent.rs` (host fn `model_check`), `runtime-js/src/harness-adapter.ts` (keeps the booted `models` and model ref for `pidroid/model.ts`), `runtime-js/src/entry.ts` (test export `debugModelComplete(req)`, which calls `bind("model-probe").complete(req)` from `src/pidroid/model.ts` directly), `tests/fixtures/host_table.txt`

**Interfaces:**
- Consumes: `ProviderConfig`, `Broker::authorize`, Capability `Model`; pi-ai's `completeSimple` (or the equivalent in `@earendil-works/pi-ai` 1.6.0) with the boot `models`.
- Produces:

```ts
// "pidroid:model"
export function bind(ext: string): {
  complete(req: { system?: string; messages: { role: "user" | "assistant"; text: string }[]; maxTokens?: number }, context?: Context): Promise<{ text: string }>;
};
```

```rust
// host fn model_check {ext, call?, provider} -> {provider, modelId}: authorizes model:<provider>;
// any provider but the configured one is CapabilityDenied (default deny)
```

- [ ] **Step 1: Write the failing tests** (`pidroid_model.rs`, ScriptedServer with the hello fixture):
  - `complete_goes_through_egress`: `debug_call("debugModelComplete", …)` with `{messages:[{role:"user",text:"hi"}]}`; it returns the fixture's text; the mock recorded one request whose `x-api-key` is `test-key` (Rust injected it); `ModelBudget::status().requests` grew by 1.
  - `other_provider_denied`: `model_check {provider:"openai", ext:"t"}` rejects `CapabilityDenied`.
  - `max_tokens_bounds`: `maxTokens: 0` and `5000` reject with `invalid` before any request.
  - Update `tests/approvals.rs` `no_host_fn_answers_approvals` for the new host-table entry.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm run build && npm run build:conformance && cd ../core && cargo test -p pidroid-core --features test-hooks --test pidroid_model --test approvals`. Expected: FAIL.
- [ ] **Step 3: Implement it.** `complete` calls `model_check` first, then makes one non-streaming request through pi-ai with the boot model and auth (the placeholder; Rust egress swaps it). No retries of its own.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: pidroid:model, model calls checked against model:<provider>"`.

### Task 3: The pruned A2UI catalog in Rust, `surfaces.db` version 2 and `pidroid:surface`

**Files:**
- Create: `core/schema/a2ui/pruned.json`, `runtime-js/src/builtins/a2ui/catalog.ts` (`pidroidCatalog`, `PIDROID_NOTES`; Task 5 adds the rest), `core/pidroid-core/src/a2ui.rs`, `runtime-js/src/pidroid/surface.ts`, `core/pidroid-core/tests/pidroid_surface.rs` (`[[test]]`, test-hooks)
- Modify: `runtime-js/package.json` (`@a2ui/web_core` 0.16.1 direct), `runtime-js/build.mjs` (writes `dist/a2ui-catalog.json` and `dist/a2ui-common-types.json`), `core/pidroid-core/Cargo.toml` (`jsonschema`), `surfaces.rs`, `agent.rs` (host fn `surface_update`), `ui/app.rs` (Home reloads on store changes), `ui/api/types.rs` (`UiSurface`/`UiSurfaceInput` gain `surface_key`, `conversation_id`), `tests/surfaces.rs`, `tests/fixtures/host_table.txt`, `ui/test/catalog_test.dart`
- Test: as above, plus `ui/test/catalog_test.dart` (`renderer_matches_pruned_catalog`)

**Interfaces:**
- Consumes: `SurfaceStore`, `MAX_SURFACE_BYTES`, `MAX_SURFACES` (1c).
- Produces:

```json
// core/schema/a2ui/pruned.json — the single list of what PiDroid does not offer the agent
{ "components": [], "functions": [] }   // emptied by the owner, 2026-11-27; names listed here are removed from the agent's catalog
```

```ts
// runtime-js/src/builtins/a2ui/catalog.ts
export const PIDROID_NOTES: string;                 // appended to the catalog instructions (exact text below)
export function pidroidCatalog(): CatalogConfig;    // basicCatalog (v1) with instructions cut at "\n## Examples" + PIDROID_NOTES (Catalog.copyWith),
                                                    // pruned by pruned.json (ComponentPruningTransformer, FunctionPruningTransformer); keeps the basic id
```

- **`PIDROID_NOTES`** (exact): `\n\n## PiDroid\nModal shows its content inline, below its trigger, inside the surface; it is not an overlay.`

```rust
// a2ui.rs
pub const CATALOG_JSON: &str;        // include_str! of runtime-js/dist/a2ui-catalog.json (pruned basicCatalog.toJson())
pub fn validate_components(components: &serde_json::Value) -> Result<(), String>;  // 1c shape checks + each component against its catalog schema
pub fn apply_pointer(data: &mut Value, pointer: &str, value: Value) -> Result<(), String>;  // A2UI updateDataModel semantics: "/" replaces (must be an object); missing parents are created as objects
// surfaces.rs (SURFACES_VERSION = 2)
pub struct SurfaceInput { pub catalog_id: String, pub components_json: String, pub data_json: String, pub surface_key: String, pub conversation_id: Option<String> }
impl SurfaceStore {
    pub fn update_data(&self, surface_key: &str, pointer: &str, value: Value, now_ms: u64) -> Result<usize, SurfaceError>;  // all rows with that key; all-or-nothing
    pub fn changes(&self) -> watch::Receiver<u64>;
}
// host fn surface_update {ext, call?, surfaceId, path, value} -> {updated}: authorizes surface:write
```

```ts
// "pidroid:surface"
export function bind(ext: string): { update(surfaceId: string, path: string, value: unknown, context?: Context): Promise<{ updated: number }> };
```

- **`surfaces.db` version 2** adds `surface_key TEXT NOT NULL` (the A2UI `surfaceId`; `^[A-Za-z0-9_-]{1,64}$`) and `conversation_id TEXT` (nullable) to the 1c table. Version 1 is refused with the 1c "delete the data directory" error.

- [ ] **Step 1: Write the failing tests.**
  - `pidroid_surface.rs`:
    - `update_refreshes_pinned_data`: pin a surface with key `weather` and data `{"t":1}`; `surface_update {surfaceId:"weather", path:"/t", value:2}` returns `{updated:1}`; `watch_home` publishes data `{"t":2}` within 2 s.
    - `unknown_key_updates_nothing`: returns `{updated:0}`; Home unchanged.
    - `surface_update_over_cap_refused` (Review Focus 4): a 200 KiB value on a surface already holding 100 KiB of data rejects `LimitExceeded`; the stored data is byte-identical.
    - `surface_update_bad_pointer_refused` (Review Focus 4): `path` `"t"` (no slash) and `"/"` with an array value reject `invalid`; Home unchanged.
    - `surface_write_denied`: with a capability-wide deny on `surface:write`, `CapabilityDenied`.
  - `surfaces.rs`: `pin_checks` adds two cases: a `Text` without `text` (catalog schema) and a `Chart` component (not in the catalog) are `Invalid`; `old_version_refused` now sets version 1; `pin_keeps_key_and_conversation`.
  - `a2ui.rs` unit tests: `apply_pointer_creates_parents`, `apply_pointer_root_replaces`, `apply_pointer_escapes` (`/a~1b` and `/a~0b`).
  - `catalog_test.dart` `renderer_matches_pruned_catalog`: read `../core/schema/a2ui/pruned.json` and `../runtime-js/dist/a2ui-catalog.json`; every component in the JSON exists in `pidroidCatalog().components`; every name in `pruned.components` is absent from the JSON and present in the renderer; every name in `pruned.functions` is absent from the JSON's functions (both lists are empty now, so this guards the mechanism).
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm run build && cd ../core && cargo test -p pidroid-core --features test-hooks --test pidroid_surface --test surfaces --lib a2ui`, then `cd ../ui && flutter test test/catalog_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement it.**
  - `build.mjs` bundles `src/builtins/a2ui/catalog.ts` for Node with esbuild, imports it, and writes `pidroidCatalog().transformedCatalog.toJson()`; the skill in Task 5 uses the same function, so the two cannot drift. It also writes the web_core common-types document the catalog's `$ref`s name, as `dist/a2ui-common-types.json`. `scripts/test.sh` already builds runtime-js before cargo.
  - The `jsonschema` validator registers the common types under the `$id` the refs use and compiles one validator per component at first use (`OnceLock`).
  - `App` reloads Home on every `SurfaceStore::changes` tick (in the per-agent task 1c added for the inbox).
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js ui && git commit -m "feat: catalog-checked surfaces, surfaces.db v2 and pidroid:surface data refreshes"`.

### Task 4: Bundled resources: the read-only `/resources` mount (docs, examples, skills, package sources) and the `docs` and `skills` sections (owner addition)

Pi Durable ships no agent-facing docs. This task follows pi-coding-agent 1.6.1 (research note §2): Markdown docs and examples ship with the app, the model reads them with its ordinary `read` tool, and system-prompt sections point at them. The owner generalized this into one read-only mount of bundled resources. It also carries generated skills (the `a2ui` skill, Task 5) and the sources of the packages extensions import, so the agent can read the real API when it writes extensions.

**Layout** (`/resources`, rebuilt at build time from the pinned `node_modules` and the repository):

| Path | Contents |
|---|---|
| `/resources/README.md` | main documentation (adapted upstream README) |
| `/resources/docs/{how-pi-works,extensions,skills,codemode}.md` | adapted docs |
| `/resources/examples/extensions/{hello.ts,notes-db.ts,ask-before-sharing.ts}` | worked examples |
| `/resources/LICENSE-pi-coding-agent.md` | upstream's MIT license for the adapted docs |
| `/resources/skills/<name>/…` | generated skills (Task 5: `a2ui`) |
| `/resources/src/<package>/` | per package: `package.json`, `README*`, `CHANGELOG*`, `LICENSE*` (when shipped), `**/*.js`, `**/*.d.ts`; chord also its `src/`; never `*.map` |

- **Packages in `/resources/src/`:**
  - `@earendil-works/pi-durable`, `@earendil-works/pi-ai`, `@earendil-works/pi-schema`, `@earendil-works/chord` and `@earendil-works/pi-codemode`. The built-ins import the first four; codemode is Phase 2.
  - Not `@a2ui/agent` or `@a2ui/web_core` (owner, 2026-11-27): extensions draw UI through the a2ui built-in, `pidroid:surface` and the generated A2UI skill, not the SDK internals.
- **Licenses:** the `@earendil-works` packages ship no LICENSE file; their `package.json` (kept) says MIT. A package that does ship a `LICENSE*` keeps it.
- **Size, measured 2026-11-27** on the pinned `node_modules` with `.map` files excluded: about 7.2 MB uncompressed: chord 3.5 MB (with its 14 KB `src/`), pi-durable 1.9 MB, pi-ai 1.4 MB, pi-schema 0.3 MB, pi-codemode 0.2 MB, plus the docs.
- **Embedding:** native libraries are stored uncompressed in the APK, so Rust embeds one **gzip-compressed tar** (`runtime-js/dist/resources.tar.gz`), not loose files. The bytes come from `include_bytes!`, and the archive is unpacked with the existing `tar` crate plus `flate2` (widely used; 1d-R6).

**Files:**
- Create:
  - `runtime-js/agent-docs/README.md`;
  - `runtime-js/agent-docs/docs/{how-pi-works,extensions,skills,codemode}.md`;
  - `runtime-js/agent-docs/examples/extensions/{hello.ts,notes-db.ts,ask-before-sharing.ts}`;
  - `runtime-js/agent-docs/LICENSE-pi-coding-agent.md`;
  - `runtime-js/scripts/resources.mjs` (assembles `dist/resources/` and `dist/resources.tar.gz`; called by `build.mjs`);
  - `runtime-js/src/builtins/docs/{index.ts,package.json}`;
  - `runtime-js/test/resources.test.mjs`;
  - `core/pidroid-core/src/resources.rs`;
  - `core/pidroid-core/tests/resources.rs` (`[[test]]`, test-hooks).
- Modify:
  - `runtime-js/build.mjs`;
  - `core/schema/capabilities.schema.json`: `Mount` gains `"/resources"`; regenerate the Rust and TS types;
  - `broker/capability.rs`: `fs:/resources:read` default allow (owner-approved, 2026-11-27);
  - `vfs/*`: mount `/resources`, read-only;
  - `agent.rs`: `install_resources` in `Agent::start` before the runtime boots;
  - `export.rs`: `vfs/resources` is not exported, and a restore leaves it to the next start;
  - `approvals.ts`: `MOUNTS` gains `/resources`;
  - `Cargo.toml`: `flate2`.

**Interfaces:**
- Produces:

```rust
// resources.rs
pub static RESOURCES_TGZ: &[u8];                                  // include_bytes! of runtime-js/dist/resources.tar.gz
pub const RESOURCES_SHA256: &str;                                 // computed by build.rs from the archive
/// Unpacks RESOURCES_TGZ into <data>/vfs/resources (via vfs/resources.tmp, then a swap) unless
/// <data>/vfs/resources/.sha256 already holds RESOURCES_SHA256; returns whether it unpacked.
pub fn install_resources(vfs_root: &Path) -> std::io::Result<bool>;
```

```js
// scripts/resources.mjs
export async function buildResources({ out, packages, skills }): Promise<{ files: number; bytes: number }>;
// regular files only; every entry path checked to stay inside `out`; deterministic order and mtime 0, so the digest is stable
```

```ts
// builtins/docs: sections "docs" and "skills" (both tagged); the skills list is dist/skills.json, imported at build time
export function skillsSection(skills: { name: string; description: string; location: string }[]): string | undefined;   // undefined when empty
```

- **Sources of the docs.** Get upstream with `npm pack @earendil-works/pi-coding-agent@1.6.1` in a scratch directory and extract it there. Do not add it as a dependency.
- **The docs, file by file:**
  - `README.md` and `docs/how-pi-works.md`: adapt upstream's, keeping their section order and headings. Replace terminal and CLI material with PiDroid's facts: Android, the VFS mounts, approvals.
  - `docs/skills.md`: upstream's text. Its first paragraph says that built-in skills under `/resources/skills` (such as `a2ui`) are listed today, and that user skills under `/files/skills` arrive in Phase 2.
  - `docs/codemode.md`: upstream's text, opening with a note that codemode arrives in Phase 2.
  - `docs/extensions.md`: rewritten for pi-durable's `defineExtension`/`defineTool`/`section`/`hook`, PiDroid's `package.json` `"pidroid"` key, the four `pidroid:*` modules (the signatures in Tasks 1–3 and 9), declared capabilities and approvals (spec §7.3 steps 1–7), and tool views. It keeps upstream's top-level section structure (headings in the same order, those with no PiDroid equivalent dropped). It points at `/resources/src/<package>/` for the exact API, and says that installing an extension arrives in Phase 2.
  - **Examples:** three small extensions written against the real APIs. Each example must type-check.
  - **Attribution:** every adapted file starts with `> Adapted from the pi-coding-agent 1.6.1 documentation by Mario Zechner (MIT; see /resources/LICENSE-pi-coding-agent.md).` The license file is the standard MIT text with `Copyright (c) Mario Zechner`.
  - **Dropped:** TUI, themes, keybindings, RPC, CLI, terminal, desktop and other platform docs.
- **Section `docs`**, exact text, from upstream's `promptSections.docs` adapted:

  ```text
  PiDroid documentation (read only when the user asks about the harness itself, its extensions, skills, codemode or how PiDroid works):
  - Main documentation: /resources/README.md
  - Additional docs: /resources/docs
  - Examples: /resources/examples (extensions)
  - Package sources: /resources/src (Pi Durable, pi-ai, pi-schema, chord, pi-codemode: README, .d.ts types and compiled .js)
  - When reading PiDroid docs or examples, resolve docs/... under Additional docs and examples/... under Examples, not the current working directory
  - When asked about: how PiDroid works (docs/how-pi-works.md), extensions (docs/extensions.md, examples/extensions/), skills (docs/skills.md), codemode scripts (docs/codemode.md)
  - Before implementing harness changes, read the relevant docs and examples in full, following related cross-references.
  ```

- **Section `skills`**: upstream's `formatSkillsForPrompt` text with the read tool:

  ```text
  The following skills provide specialized instructions for specific tasks.
  Use the read tool to load a skill's file when the task matches its description.
  Resolve relative paths against the skill's directory (parent of SKILL.md). Use absolute paths in tool calls.

  <available_skills>
    <skill>
      <name>{name}</name>
      <description>{description}</description>
      <location>{location}</location>
    </skill>
  </available_skills>
  ```

  It has one `<skill>` per entry of `dist/skills.json`; names and descriptions are XML-escaped.

- [ ] **Step 1: Write the failing tests.**
  - `resources.rs`:
    - `resources_installed_and_readable`: after `Agent::start`, `vfs_info` succeeds on `/resources/docs/extensions.md` and on `/resources/src/@earendil-works/pi-durable/package.json`; the `read` tool (a tool-read fixture on `/resources/README.md`) runs with no approval.
    - `resources_are_read_only`: `vfs_write` to `/resources/x.md` rejects `CapabilityDenied`; a `write` tool call to `/resources/README.md` ends `CapabilityDenied` with no card.
    - `unpacked_only_when_changed`: the second `Agent::start` on the same directory returns `false` from `install_resources` and leaves an inode-identical `README.md`; after `.sha256` is edited, the next start unpacks again and removes a stray file.
    - `resources_not_exported`: `ExportSummary` lists no `vfs/resources/` entry.
    - `section_text`: the first request's system prompt contains the `docs` section above verbatim.
  - `resources.test.mjs`:
    - `no_maps_and_licenses_kept`: `dist/resources/` has no `*.map`; each of the five `src/@earendil-works/<package>/package.json` exists; nothing under `src/@a2ui/`.
    - `examples_typecheck`: `tsc --noEmit` over `agent-docs/examples/**` with `modules.d.ts`.
    - `attribution_present`: every adapted `.md` starts with the attribution line.
    - `no_dropped_topics`: no doc mentions `keybindings`, `themes.md`, `tui.md` or `rpc`.
    - `archive_is_deterministic`: building twice gives the same SHA-256.
    - `skills_section_format`: `skillsSection([{name:"a", description:"x < y", location:"/resources/skills/a/SKILL.md"}])` equals the template with `x &lt; y`; `skillsSection([])` is `undefined`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm test` and `cd core && cargo test -p pidroid-core --features test-hooks --test resources`. Expected: FAIL.
- [ ] **Step 3: Write the docs and implement the bundle and the mount.** `dist/skills.json` is `[]` until Task 5.
- [ ] **Step 4: Verify and measure.**
  - Run `scripts/test.sh`. Expected: PASS.
  - Measure what the resources add:
    - build the release APK before and after this task (`git stash` or the previous commit) and record both sizes;
    - record `dist/resources.tar.gz`'s size;
    - record the first-start unpack time on the emulator (`PidroidCore resources unpacked in <ms>` log line).

    Write the three numbers into this plan's Rulings (1d-R6) and the commit message. Expect roughly 2 MB compressed. If the APK grows by more than 5 MB, stop and ask the owner before going on.
- [ ] **Step 5: Commit.** Run `git add core runtime-js docs && git commit -m "feat: read-only /resources mount with adapted docs, examples, skills and package sources"`.

### Task 5: The a2ui built-in: the on-demand `a2ui` skill (Express), `render_ui`, `update_surface_data`, conformance fixtures and the `Intl` revisit

The A2UI instructions are **not** in the system prompt (owner, 2026-11-27). The `skills` section (Task 4) lists one `a2ui` skill, and the agent reads its files from `/resources/skills/a2ui/` when it wants to draw UI.

**What the SDK offers** (`@a2ui/agent` 0.2.1, checked):
- `SkillGenerator(new ExpressFormat([catalog])).generateSkillSet()` gives two skills:
  - `a2ui-core/SKILL.md`, from `generateCoreSkill()`: the Express output contract, grammar rules and system functions. This is the overall A2UI guidance, separate from any catalog (about 4.9 KB).
  - `a2ui-basic/SKILL.md`, from `generateCatalogSkill()`: the catalog reference (about 15 KB), in sections `## Positional Component Signatures` (about 9.8 KB), `## Positional Function Signatures` (about 4.5 KB), `## Catalog Instructions`, `## Catalog Guidelines`, and the PiDroid notes.
- The SDK has **no finer split** (per component or per group). `build.mjs` therefore splits the catalog skill's content along its own `## ` sections at build time (1d-R1).

**Files:**
- Create: `runtime-js/src/builtins/a2ui/{index.ts,skill.ts,package.json}`, `runtime-js/test/a2ui.test.mjs`, `core/schema/a2ui/fixtures/{text,column_list,form_action,template_list,card_icon,tabs_modal}.json`, `core/pidroid-core/tests/render_ui.rs` (`[[test]]`, test-hooks), `core/pidroid-core/tests/fixtures/anthropic_render_ui.sse`
- Modify: `runtime-js/src/builtins/a2ui/catalog.ts` (`compileUi`), `runtime-js/build.mjs` (writes the skill files into `dist/resources/skills/a2ui/` and its entry into `dist/skills.json`), `runtime-js/src/harness-adapter.ts` (install `a2ui`), this plan's Rulings (the Intl note)

**Interfaces:**
- Consumes: `pidroidCatalog()` (Task 3); `pidroid:surface` (Task 3); the `skills` section and `dist/resources` (Task 4); from `@a2ui/agent`: `SkillGenerator`, `ExpressFormat`, `A2uiGenerator`, `parseResponse`.
- Produces:

```ts
// builtins/a2ui/skill.ts (run by build.mjs)
export const CORE_PATCHES: readonly (readonly [from: string, to: string])[];   // empty now; each `from` must occur exactly once
export function skillFiles(): Record<string, string>;   // file name (relative to skills/a2ui/) -> contents
// builtins/a2ui/catalog.ts, added here:
export function compileUi(ui: string): { messages: AgentToRendererMessage[]; surfaceIds: string[] };  // Express; throws A2uiError / Error
// builtins/a2ui/index.ts
export const A2ui: Extension;   // name "a2ui": tools render_ui and update_surface_data (no prompt section)
// render_ui details: { messages: AgentToRendererMessage[], surfaceIds: string[], _pidroid }
```

- **Skill files** (`/resources/skills/a2ui/`):

  | File | Contents |
  |---|---|
  | `SKILL.md` | frontmatter `name: a2ui`, `description: Show interactive UI (lists, forms, cards, summaries) in the conversation and on Home. Read before calling render_ui.`; then the body below |
  | `core.md` | the `a2ui-core` skill's content (frontmatter dropped), with `CORE_PATCHES` applied |
  | `components.md` | the catalog skill's `## Positional Component Signatures` section |
  | `functions.md` | its `## Positional Function Signatures` section |
  | `guidelines.md` | its remaining sections (`## Catalog Instructions`, `## Catalog Guidelines`, `## PiDroid`) |

- **`SKILL.md` body** (exact):

  ```text
  Draw UI with the render_ui tool. Its "ui" argument is one A2UI Express block, <a2ui> … </a2ui>, written as these files describe.

  Read first:
  - core.md: the Express syntax and rules (read it in full before your first render_ui call)
  - guidelines.md: layout and validation guidance for this catalog

  Reference, read as needed:
  - components.md: every component's positional signature
  - functions.md: every function's positional signature

  Each render_ui call must create every surface it shows in full; calling it again with the same surfaceId replaces that surface. The user can pin a surface to Home; to refresh a pinned surface's data later, call update_surface_data.
  ```

- **`CORE_PATCHES`** is empty: with nothing pruned, the Express base rules name no missing component. The mechanism stays for any later pruning. A patch is an exact `[from, to]` pair; for example, pruning `Image` again would need `["itemTemplate = Image($url)", "itemTemplate = Text($name)"]`, and pruning `DateTimeInput` would need `["Values for date-time inputs (e.g. in DateTimeInput) must strictly use RFC 3339", "Values for date-time inputs must strictly use RFC 3339"]`.

- **Skills list entry:** `{name: "a2ui", description: <the frontmatter description>, location: "/resources/skills/a2ui/SKILL.md"}`.
- **`render_ui`** parameters `{ ui: string }`, `replay: "safe"`. It parses with an Express `A2uiRequestProcessor` for the pruned catalog (`parseResponse(ui)`) and keeps only the `a2ui` parts. It errors with `No <a2ui> block found.` when there are none, and with the `A2uiError` message when parsing fails. Serialized details over 64 KiB error with `UI too large: <n> bytes (at most 65536).` The output text is `Shown: <surfaceIds joined by ", ">.` Its tool description says `Show UI. Read the a2ui skill (/resources/skills/a2ui/SKILL.md) before the first call.`
- **`update_surface_data`** parameters `{ surfaceId: string, path: string, value: unknown }`, declared `{kind:"surface"}`, `replay: "safe"`. It calls `pidroid:surface`'s `update`, and its output is `Updated <n> pinned surface(s).`
- **Fixtures** (`core/schema/a2ui/fixtures/<name>.json`): `{ "ui": "<a2ui>…</a2ui>", "messages": [...], "expectText": ["…"] }`. The runtime test checks `compileUi(ui).messages` equals `messages`; Task 14 renders `messages` in Flutter.

- [ ] **Step 1: Write the failing tests.**
  - `a2ui.test.mjs`:
    - `nothing_pruned_in_any_skill_file`: for every file of `skillFiles()`, and for `dist/resources/skills/a2ui/*` after a build, no name in `core/schema/a2ui/pruned.json` (components and functions) appears as a whole word (`\bName\b`), and no `https://example.com` appears.
    - `core_patches_apply_once`: each `CORE_PATCHES` `from` occurs exactly once in the unpatched core text. This test fails loudly if an SDK upgrade changes the rules.
    - `split_is_lossless`: `components.md` + `functions.md` + `guidelines.md` together equal the catalog skill's content (modulo the joining newlines), and `components.md` mentions `Modal` and the `## PiDroid` note is in `guidelines.md`.
    - `skill_matches_renderer_catalog`: every component name in `components.md`'s signatures (`• Name(`) exists in `dist/a2ui-catalog.json`, and vice versa.
    - `fixtures_compile`: each fixture's `compileUi(ui).messages` deep-equals its `messages` (`UPDATE_FIXTURES=1` rewrites them).
    - `render_ui_rejects_unknown_component` (Review Focus 1): a block using `Chart(…)` throws an error whose message names `Chart`.
    - `pruning_mechanism`: `skillFiles()` built with a test pruned list `{components:["Image","DateTimeInput"], functions:["openUrl"]}` and the two example patches above contains none of the three names (whole words).
    - `no_block_is_error`: plain text throws `No <a2ui> block found.`
  - `render_ui.rs` (ScriptedServer):
    - `render_ui_turn`: `anthropic_render_ui.sse` (a `render_ui` call with fixture `text`) then hello; the feed's `Tool` item `render_ui` is done, not an error; its `details_json` holds `messages` and `surfaceIds: ["main"]`.
    - `render_ui_too_large_is_error` (Review Focus 1): a scripted call whose `ui` is a valid block with a 70 KiB text gives an error tool result starting `UI too large`, and the item's `details_json` holds no `messages`.
    - `skill_listed_not_inlined`: the first model request's system prompt contains `<name>a2ui</name>` and `/resources/skills/a2ui/SKILL.md`, and does not contain `Positional Component Signatures`.
    - `skill_files_readable`: `vfs_info` on `/resources/skills/a2ui/core.md` succeeds.
  - **`Intl` revisit** (1a R-d, owner: FormatJS only on a concrete need): run `npm run intl-audit` and `cargo test -p pidroid-core --features test-hooks --test intl`. If a member is used that the polyfill lacks, add it to `intl-polyfill.ts` with a case in `tests/intl.rs`. Record the audit counts in this plan's Rulings (1d-R9).
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm test`, then `npm run build && cd ../core && cargo test -p pidroid-core --features test-hooks --test render_ui`. Expected: FAIL.
- [ ] **Step 3: Implement it.** `build.mjs` bundles `skill.ts` for Node (as Task 3 does for `catalog.ts`). The Express processor in `catalog.ts` is built once per runtime, at the first `render_ui` call.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS. Note the bundle size and the boot time from `tests/agent_lifecycle.rs`'s timing log in the commit message.
- [ ] **Step 5: Commit.** Run `git add core runtime-js docs && git commit -m "feat: a2ui built-in: on-demand Express skill split from the SDK output, render_ui and fixtures"`.

### Task 6: The user-instructions built-in and its Settings page

**Files:**
- Create: `runtime-js/src/builtins/user-instructions/{index.ts,package.json}`, `ui/lib/settings/instructions_page.dart`, `core/pidroid-core/tests/user_instructions.rs` (`[[test]]`, test-hooks)
- Modify: `harness-adapter.ts` (install), `ui/app.rs`, `ui/api/mod.rs` (`instructions`, `set_instructions`), `ui/lib/gateway/{gateway,rust_gateway}.dart`, `ui/lib/settings/settings_page.dart` (tile **Instructions**), `ui/test/settings_test.dart`

**Interfaces:**
- Consumes: the VFS env (`readTextFile`; `fs:/files:read` allow).
- Produces:

```rust
impl App {
    pub async fn instructions(&self) -> Result<String, AppError>;          // "" when the file is absent
    pub async fn set_instructions(&self, text: &str) -> Result<(), AppError>;   // > 32 KiB: Invalid; atomic replace of <data>/vfs/files/instructions.md (trusted UI path, no broker)
}
```

```dart
Future<String> instructions();
Future<void> setInstructions(String text);
```

- **Section** `user_instructions` (tagged), rendered only when the file is non-empty: `The user's standing instructions (from /files/instructions.md, which the user edits in Settings). Follow them unless they conflict with a request in the conversation:\n\n<content>`, with the content cut at 32 KiB and the line `[cut at 32 KiB]` appended when cut. A read error renders nothing.

- [ ] **Step 1: Write the failing tests.**
  - `user_instructions.rs`: `section_carries_instructions` (`set_instructions("Answer in French.")`, then a hello turn: the request's system prompt contains `<user_instructions>` and `Answer in French.`); `no_file_no_section`; `too_long_refused` (32 KiB + 1 is `Invalid`, the file is unchanged); `agent_edits_show_up` (the agent's own `write` of `/files/instructions.md`, with a grant, is read by the next turn).
  - `settings_test.dart`: `instructions_roundtrip` (the page loads the text, **Save** calls `setInstructions`, a 33 KiB paste shows `Too long (at most 32 KiB).` and does not call it).
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test user_instructions` and `cd ui && flutter test test/settings_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement it.** Regenerate frb (`scripts/test.sh` checks for drift).
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js ui && git commit -m "feat: user-instructions built-in and the Instructions settings page"`.

### Task 7: The fs-search built-in (`grep`, `find`, `ls`)

**Files:**
- Create: `runtime-js/src/builtins/fs-search/{index.ts,search.ts,package.json}`, `runtime-js/test/fs-search.test.mjs`, `core/pidroid-core/tests/fs_search.rs` (`[[test]]`, test-hooks), `tests/fixtures/anthropic_tool_grep.sse`
- Modify: `harness-adapter.ts` (install), `approvals.ts` (`fsPathOrCwd("read")`: a missing `path` declares the conversation's cwd)

**Interfaces:**
- Consumes: `ExecutionEnv.listFiles` (gitignore semantics, 1a R-a), `readTextFile`, `fileInfo`.
- Produces: the tools, with pi-coding-agent's parameter names, all `replay: "safe"`, declared `fs:<mount>:read` on `path`:

```ts
grep: { pattern: string; path?: string; glob?: string; ignoreCase?: boolean; literal?: boolean; context?: number; limit?: number }  // limit default 100, max 1000
find: { pattern: string /* glob */; path?: string; limit?: number }                                                          // default 1000
ls:   { path?: string; limit?: number }                                                                                      // default 500; directories end with "/"
// pure helpers in search.ts (unit-tested in node):
export function grepText(text: string, re: RegExp, context: number): { line: number; text: string }[];
export function globToRegExp(glob: string): RegExp;   // **, *, ?, {a,b}; matched against the path relative to `path`
```

- **Output** is upstream's format: `path:line: text` (context lines `path-line- text`). Lines are cut at 500 characters. Files over 1 MiB and binary files (a NUL in the first 8 KiB) are skipped. When a limit is hit, the last line is `[limit of <n> reached; narrow the search]`. `outputLimits.maxBytes` is 50 KB. Details: `{ matches: number, files: number, truncated: boolean }`.
- **Tool views** in `package.json`: `grep`, `find` and `ls` with icon `search`, summaries `{args.pattern} in {args.path}` / `{args.pattern}` / `{args.path}`, and no `components`.

- [ ] **Step 1: Write the failing tests.**
  - `fs-search.test.mjs`: `glob_cases` (`**/*.md` matches `a/b.md` and `b.md`, not `b.mdx`; `{a,b}.ts`); `grep_context_and_cut` (a 2,000-character line is cut to 500; context 1 gives the neighbouring lines); `literal_escapes` (`a.b` with `literal` does not match `axb`).
  - `fs_search.rs`: `grep_finds_in_files` (`/files/notes/a.md` holds `needle`; `anthropic_tool_grep.sse` calls `grep {pattern:"needle", path:"/files"}`; the tool result is `/files/notes/a.md:1: needle` with no approval); `gitignore_respected` (a `.gitignore` inside a git work tree under `/workspace` hides a file); `limit_note` (150 matching lines with the default limit end with the limit line); `shared_listing_asks` (a `grep` on `/shared` parks on an approval, 1c-R10).
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm test`, then `npm run build && cd ../core && cargo test -p pidroid-core --features test-hooks --test fs_search`. Expected: FAIL.
- [ ] **Step 3: Implement it.**
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: fs-search built-in: grep, find and ls over the VFS"`.

### Task 8: The web-fetch built-in

**Files:**
- Create: `runtime-js/src/builtins/web-fetch/{index.ts,html-text.ts,package.json}`, `runtime-js/test/web-fetch.test.mjs`, `core/pidroid-core/tests/web_fetch.rs` (`[[test]]`, test-hooks), `tests/fixtures/anthropic_tool_web_fetch.sse`
- Modify: `harness-adapter.ts` (install), `runtime-js/package.json` (`html-to-text` 10.0.1), `core/pidroid-core/src/shims/*` (`atob`/`btoa`, only if QuickJS-ng lacks them: `shims_atob` in `tests/shims.rs`)

**Interfaces:**
- Consumes: global `fetch` (Rust egress: grants, SSRF filter, manual redirects re-checked per hop).
- Produces:

```ts
web_fetch: { url: string; maxBytes?: number }   // GET only; maxBytes default 1 MiB, max 4 MiB; replay "safe"
// declared: [{ kind: "net", origin: new URL(url).origin, method: "GET", url }]
export function htmlToText(html: string): string;   // html-to-text's convert(html, {wordwrap: false, selectors: [{selector: "img", format: "skip"}]})
// details: { status, url /* final */, contentType, bytes, truncated }
```

- **Output:** the first line is `HTTP <status> <final url> (<content type>)`, followed by the body. HTML bodies pass through `htmlToText`; `text/*`, JSON and XML bodies go as-is. Any other type gives `[<n> bytes of <type> not shown]`. `outputLimits.maxBytes` is 64 KB. A host error (for example `CapabilityRequired: net:https://other.example …`) becomes an error result with that text, so the model can call `request_grant`.
- **Tool view:** icon `web`, summary `{args.url}`, components: a `Column` with a `Text` bound to `/details/status` and one bound to `/details/contentType`.

- [ ] **Step 1: Write the failing tests.**
  - `web-fetch.test.mjs`: `html_to_text_cases` (scripts and styles gone, `<p>` and `<br>` become line breaks, `&amp;` and `&#x27;` decoded, images skipped); `declares_exact_get`.
  - `web_fetch.rs` (a second ScriptedServer serves the page; tests rewrite the page origin to loopback, Ruling 8):
    - `fetch_after_approval`: the first `web_fetch` parks; the card's fields are `origin`, `method` `GET`, `url`; `Allow(Once)`; the result starts `HTTP 200`.
    - `redirect_to_other_origin_is_refused` (Review Focus 3): the granted page answers 302 to another loopback origin; the result is an error starting `CapabilityRequired: net:`, and no second card appears for that call.
    - `private_address_blocked` (Review Focus 3): a granted hostname resolving (test DNS override) to `10.0.0.1` gives an error result starting `SsrfBlocked`.
    - `binary_not_shown`: `image/png` gives `[… bytes of image/png not shown]`.
    - `html_converted_in_quickjs`: an HTML page with `<h1>Hi &amp; bye</h1><script>x()</script>` gives a body containing `HI & BYE` and no `x()` (proves the package runs under QuickJS).
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm test`, then `npm run build && cd ../core && cargo test -p pidroid-core --features test-hooks --test web_fetch`. Expected: FAIL.
- [ ] **Step 3: Implement it.** Note the bundle size change in the commit message.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: web-fetch built-in through Rust egress"`.

### Task 9: `pidroid:device`, the device built-in, the Android provider and silent summary re-posts

**Files:**
- Create: `core/pidroid-core/src/device.rs`, `runtime-js/src/pidroid/device.ts`, `runtime-js/src/builtins/device/{index.ts,package.json}`, `core/pidroid-core/tests/device.rs` (`[[test]]`, test-hooks), `ui/android/app/src/main/java/app/pidroid/device/DeviceProvider.kt`, `ui/android/app/src/main/res/xml/file_paths.xml`
- Modify: `agent.rs` (`AgentConfig::device`, host fn `device_call`), `broker/capability.rs` (`card_fields` for device), `jni/bridge.rs` (`impl Device for AndroidBridge`), `HostBridge.kt` (`deviceCall`), `AndroidManifest.xml` (`androidx.core.content.FileProvider`, authority `${applicationId}.files`), `notify/ApprovalNotifier.kt` (summary), `MainActivity.kt` and `ui/lib/shell.dart` (route `chat:<conversationId>`), debug `SelfTest.kt` (suite `device`; `notify` gains a case), `scripts/emulator-selftest.sh` (suite list), `harness-adapter.ts` (install), `tests/fixtures/host_table.txt`

**Interfaces:**
- Consumes: `Broker::authorize` (device and fs read), the `Vfs` path resolution (for `share` paths), `callOf`.
- Produces:

```rust
// device.rs
pub trait Device: Send + Sync {
    /// op: "share" {realPath, mime, name} | {text, title?}; "intents.open" {url} (http(s) only; authorized as link:<origin>, Task 15); "notify.post" {title, text, conversationId?}
    fn call(&self, op: DeviceOp, args: &Value) -> Result<Value, String>;   // Ok({"shown": "activity" | "notification"})
}
pub(crate) fn validate(op: DeviceOp, args: &Value) -> Result<(), String>;   // the caps in Global Constraints
#[cfg(feature = "test-hooks")] pub struct RecordingDevice { pub calls: Mutex<Vec<(String, Value)>> }
// AgentConfig { pub device: Option<Arc<dyn Device>> }   None: device_call rejects "Unsupported: no device provider"
// host fn device_call {ext, call?, op, args}: validate -> authorize device:<op> with Params::Device{args}
//   -> share with path: also authorize fs:<mount>:read on it and resolve it to the real file -> Device::call
```

```ts
// "pidroid:device"
export function bind(ext: string): {
  share(args: { path: string } | { text: string; title?: string }, context?: Context): Promise<{ shown: string }>;
  open(url: string, context?: Context): Promise<{ shown: string }>;
  notify(args: { title: string; text: string; conversationId?: string }, context?: Context): Promise<{ shown: string }>;
};
// device built-in tools: share {path?, text?, title?}, open_url {url}, notify {title, text}; declared device requests with these args; replay "unsafe"
```

```kotlin
// HostBridge
fun deviceCall(op: String, argsJson: String): String   // {"shown": …} or {"error": message}
object DeviceProvider { fun call(ctx: Context, op: String, args: JSONObject, foreground: Boolean): JSONObject }
```

- **Android behaviour:**
  - `share`: `ACTION_SEND` through `Intent.createChooser`, with the file's FileProvider URI and `FLAG_GRANT_READ_URI_PERMISSION`. `file_paths.xml` exposes only `vfs/files`, `vfs/workspace` and `vfs/inbox`. Text goes in `EXTRA_TEXT`; nothing over 100 KB ever travels as an extra.
  - `intents.open`: `ACTION_VIEW`.
  - **In the background** (`ApprovalNotifier.foreground()` false), both post a notification on channel `agent` ("From the agent") whose tap runs the same intent, and return `notification`.
  - `notify.post`: channel `agent`; tapping opens `MainActivity` with route `chat:<conversationId>` (or `chat`).
- **Silent summary** (1c carry-over): `post` keeps a `moreAlerted` flag, cleared when `more` drops to 0. A summary posted while the flag is set (after a swipe or a return from the foreground) is built silent, the way `build(…, silent = true)` builds approvals.

- [ ] **Step 1: Write the failing tests.**
  - `device.rs` (with `RecordingDevice`):
    - `notify_runs_without_card`: `debug_host_call("device_call", {op:"notify.post", args:{title:"t",text:"x"}, ext:"device"})` records one call.
    - `share_asks_with_args_on_card`: the `share` tool on `/files/a.txt` parks; the card's fields are `op` `share` and `path` `/files/a.txt`; after `Allow(Once)` the recorded `realPath` ends with `vfs/files/a.txt`.
    - `share_outside_mounts_invalid`: `/extensions/x` and `/resources/README.md` are `invalid`; nothing is recorded.
    - `open_scheme_checked`: `javascript:alert(1)` and `file:///etc/passwd` are `invalid`.
    - `notify_rate_capped`: the 21st call within an hour (`ManualClock`) rejects `LimitExceeded`.
    - `no_provider_unsupported`.
  - Self-test suite `device`:
    - `share_builds_chooser`: `DeviceProvider.call(…, "share", {realPath, mime:"text/plain", name:"a.txt"}, foreground = true)` launches a chooser whose inner intent's `ClipData` URI has authority `app.pidroid.debug.files` and carries the read-grant flag. Use an `Instrumentation.ActivityMonitor`-free check: `DeviceProvider.buildShareIntent` is separate and tested directly.
    - `background_posts_notification`: `foreground = false` posts one `agent` notification whose content intent is the chooser.
    - `notify_opens_conversation`: the posted notification's content intent carries route `chat:c1`.
  - `notify` suite `summary_repost_is_silent`: `post` with `more = 2`; cancel the summary (a swipe); `post` again with `more = 2`; the new summary has the silent group attributes.
  - `shell_test.dart` `chat_route_opens_conversation`: route `chat:c1` selects Chat and calls `openConversation('c1')` (Task 10 gateway method; until Task 10 lands, assert only the tab).
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test device`, then `scripts/emulator-selftest.sh device` and `scripts/emulator-selftest.sh notify`. Expected: FAIL.
- [ ] **Step 3: Implement it.**
- [ ] **Step 4: Verify.** Run `scripts/test.sh`, `scripts/emulator-selftest.sh device` (expected `SELFTEST DONE passed=3 failed=0 expected=3`) and `scripts/emulator-selftest.sh all` (expected: no regressions).
- [ ] **Step 5: Commit.** Run `git add core runtime-js ui scripts && git commit -m "feat: pidroid:device with share, open and notify; silent approval summary re-posts"`.

### Task 10: conversation-meta and multiple conversations (core and runtime)

**Files:**
- Create: `runtime-js/src/builtins/conversation-meta/{index.ts,package.json}`, `core/pidroid-core/tests/conversations.rs` (`[[test]]`, test-hooks)
- Modify: `harness-adapter.ts` (conversations by id; `submit` takes a conversation; the feed follows the selected one), `ui-feed.ts` (pushes carry `conversationId`; `startUiFeed`/`stopUiFeed` per conversation), `entry.ts`, `agent.rs` (host fn `ui_conversations`; `Agent::{create_conversation, select_conversation, set_conversation_meta}`; `submit` takes the conversation), `ui/conversation.rs` (`UiPush.conversation_id`), `ui/app.rs` (selection, list watch, the generation guard), `ui/api/{mod,types}.rs`, `tests/fixtures/host_table.txt`, `tests/ui_conversation.rs`

**Interfaces:**
- Consumes: `pidroid:db` (Task 1); Durable `Harness.createConversation({ownership: {kind: "ownerless"}, agent})`, `Harness.conversation(id)`.
- Produces:

```ts
// entry.ts exports
createConversation(): Promise<string>;                                   // same agent options as root
selectConversation(id: string): Promise<void>;                           // the feed now watches it; unknown id throws "NotFound: …"
setConversationMeta(id: string, patch: { title?: string; pinned?: boolean }): Promise<void>;
submit(text: string, requestId: string, conversationId?: string, attachments?: string[]): Promise<SubmitOutcome>;   // default: root; attachments: Task 11
// conversation-meta: table conversations(id TEXT PRIMARY KEY, title TEXT NOT NULL, created_ms INTEGER NOT NULL, updated_ms INTEGER NOT NULL, pinned INTEGER NOT NULL DEFAULT 0)
//   touch(id, firstText) on every submit; pushes hostCall("ui_conversations", {items}) after each change and at boot
```

```rust
// ui/api/types.rs
pub struct UiConversationMeta { pub id: String, pub title: String, pub created_ms: i64, pub updated_ms: i64, pub pinned: bool }
// UiConversation gains: pub conversation_id: String
// ui/app.rs
impl App {
    pub fn watch_conversations(&self) -> watch::Receiver<Arc<Vec<UiConversationMeta>>>;  // pinned first, then newest updated
    pub async fn new_conversation(&self) -> Result<String, AppError>;                     // creates and selects
    pub async fn open_conversation(&self, id: &str) -> Result<(), AppError>;              // selects; clears the held feed
    pub async fn set_conversation_meta(&self, id: &str, title: Option<String>, pinned: Option<bool>) -> Result<(), AppError>;
    pub fn selected_conversation(&self) -> Option<String>;                                // from the latest accepted push
}
// submit_text sends to the selected conversation
```

- **Title:** the first line of the first user text, trimmed and cut to 60 characters (with `…` when cut). With no text, `New conversation`.
- **Selection:** at boot the runtime selects the most recently updated conversation, or root.
- **Stale pushes:** `ConvFeed` drops any push whose `conversationId` differs from the one `open_conversation` asked for, until a push for that id arrives.
- **Generation guard** (1c carry-over): `ConvFeed::forward` takes a generation number. A forwarding task whose agent is gone resets `live` only while its generation is still the current one.

- [ ] **Step 1: Write the failing tests.**
  - `conversations.rs`:
    - `new_conversation_listed_and_titled`: `new_conversation()`, `submit_text("Plan the trip\nmore")`; `watch_conversations` holds it with title `Plan the trip`; the list has 2 rows after a turn in root too.
    - `submit_goes_to_selected`: a turn in conversation B; `open_conversation(A)`; the feed holds only A's entries; `open_conversation(B)` shows B's turn.
    - `stale_push_after_switch_ignored` (Review Focus 5): a turn in A held mid-stream (the mock stalls the SSE); `open_conversation(B)`; release the stall; the feed never holds A's entries while B is selected (sampled on every change), and A's turn completes (`transcript` of A).
    - `rename_and_pin`: `set_conversation_meta(id, Some("X"), Some(true))`; the list has `X` first.
    - `list_survives_restart`: after `shutdown()` and a new `App`, the list is the same.
    - `oversized_list_refused`: `debug_host_call("ui_conversations", {items: [501 rows]})` rejects `LimitExceeded`.
  - `ui/app.rs` unit test `old_forward_does_not_blank_new_live`: forward from channel 1 (generation 1), then from channel 2 (generation 2) with a live `busy: true`; drop channel 1's sender; `watch_live` still shows `busy: true`.
  - `ui_conversation.rs`: existing tests pass with `conversation_id` set to root's id.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm run build && cd ../core && cargo test -p pidroid-core --features test-hooks --test conversations --test ui_conversation --lib ui::app`. Expected: FAIL.
- [ ] **Step 3: Implement it.** Regenerate frb.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js ui && git commit -m "feat: conversation-meta and multiple conversations; guard live resets by agent generation"`.

### Task 11: Attachments and share-in

**Files:**
- Create: `runtime-js/src/builtins/attachments/{index.ts,package.json}`, `core/pidroid-core/tests/attachments.rs` (`[[test]]`, test-hooks), `ui/android/app/src/main/java/app/pidroid/Attachments.kt`
- Modify: `ui/app.rs` (`import_attachment`, `submit_text` with attachments), `ui/api/mod.rs`, `jni/mod.rs` (`Native.importAttachment`), `Native.kt`, `HostChannel.kt` (`pickAttachments`; share intents → route `share:<json>`), `MainActivity.kt` and `AndroidManifest.xml` (intent filters `SEND`/`SEND_MULTIPLE`, `*/*`), `harness-adapter.ts` (`submit` builds the user content), `ui-feed.ts` (a user entry's image blocks become `[image: <name>]`), `ui/lib/host.dart`, `ui/lib/gateway/*.dart`

**Interfaces:**
- Consumes: `Agent::submit` (Task 10).
- Produces:

```rust
impl App {
    /// Moves `src` (a file the trusted UI or Kotlin wrote) into /inbox/<kind>/<stamp>/<safe name>; kind "attachments" | "shared".
    pub async fn import_attachment(&self, kind: &str, name: &str, src: &Path) -> Result<String /* VFS path */, AppError>;
    pub async fn submit_text(&self, text: &str, attachments: Vec<String>) -> Result<SubmitOutcome, AppError>;  // each under /inbox/attachments/ or /inbox/shared/, existing, at most 8
}
pub(crate) fn safe_name(name: &str) -> String;   // last path segment; NUL, control and Cf characters dropped; leading dots dropped; cut to 120 bytes at a char boundary; "" -> "file"
```

```ts
// builtins/attachments
export async function userContent(text: string, paths: string[], env: ExecutionEnv, context: Context): Promise<UserInput>;
//   text block; per path: png/jpg/jpeg/gif/webp ≤ 3.3 MB -> image block (base64) + "Attached image: <path>"; else "Attached file: <path> (<bytes> bytes)"
// section "attachments": "Files the user attaches or shares land in /inbox (read-only for you); read them with the read tool."
```

```kotlin
object Attachments {
  /** Copies [uri] into cacheDir; images are decoded with ImageDecoder and re-encoded as JPEG (quality 85, then lower)
   *  at ≤ 2000 px and ≤ 3.3 MB. Returns {name, path, mime}. */
  fun stage(ctx: Context, uri: Uri): JSONObject
}
// HostChannel: pickAttachments() -> list of staged {name, path, mime} (PickMultipleVisualMedia for images, OpenMultipleDocuments for files)
// share intents: staged files and EXTRA_TEXT -> route "share:" + {"text": …, "files": [{name, path, mime}]}
```

- [ ] **Step 1: Write the failing tests.**
  - `attachments.rs`:
    - `import_sanitizes_names` (Review Focus 2): names `../../policy/policy.db`, `a\u{202E}gpj.exe`, 300 bytes of emoji, `""` and `.hidden`; each lands under `<data>/vfs/inbox/attachments/<stamp>/` with `safe_name` (`policy.db`, `agpj.exe`, ≤ 120 bytes, `file`, `hidden`); nothing is written outside that directory.
    - `image_reaches_model`: import a 1×1 PNG, then `submit_text("what is this", [path])`; the mock's request carries one `image` block of media type `image/png` and the text `Attached image: /inbox/attachments/…`.
    - `file_is_a_path_line`: a `.pdf` gives the `Attached file:` line and no image block.
    - `bad_attachment_paths_refused`: `/files/x`, `/inbox/../files/x`, a missing file and 9 attachments are each `Invalid`/`LimitExceeded`; nothing is submitted.
    - `oversize_import_refused`: 64 MiB + 1 is `Invalid`; the staged source is left for the caller to delete.
  - Kotlin unit test (`ui/android/app/src/test/`) `AttachmentsTest.scaledSize`: the target size for 4000×3000 is 2000×1500; for 1000×800 it is unchanged.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test attachments` and the Gradle unit tests through `scripts/test.sh`. Expected: FAIL.
- [ ] **Step 3: Implement it.** `import_attachment` renames into place when source and target share a filesystem, else copies then deletes. Regenerate frb.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js ui && git commit -m "feat: attachments and share-in through /inbox; images sized in Kotlin"`.

### Task 12: Faulted-task Retry in the Inbox

**Files:**
- Modify: `policy/mod.rs` (`NoticeKind::TaskFaulted`; `ALL` grows), `diag.rs` (adds the notice from reports), `agent.rs` (`Agent::retry_conversation`), `harness-adapter.ts` and `entry.ts` (`retryConversation`), `ui/inbox.rs` (copy), `ui/app.rs` (`retry_notice`), `ui/api/mod.rs`, `ui/lib/trusted/notice_card.dart`, `ui/lib/gateway/*.dart`
- Test: `core/pidroid-core/tests/retry.rs` (`[[test]]`, test-hooks), `ui/test/inbox_test.dart`

**Interfaces:**
- Consumes: `diag_report` (1a Task 16), `PolicyStore::add_notice`.
- Produces:

```ts
retryConversation(conversationId: string, requestId: string): Promise<SubmitOutcome>;   // submit {type: "continue", requestId}; ConversationBusy -> throws "Busy: …"
```

```rust
// diag: a report of kind task_faulted, or task_interrupted with reason restart_limit, adds a TaskFaulted notice
//   detail {conversationId, kind, restarts} (runtime strings cut to 200 bytes), one per conversation per local day
impl App { pub async fn retry_notice(&self, id: i64) -> Result<(), AppError>; }   // only TaskFaulted; dismisses on success; Busy -> Invalid("The conversation is busy. Try again when it is idle.")
```

- [ ] **Step 1: Write the failing tests.**
  - `retry.rs`:
    - `faulted_run_offers_retry`: `debug_host_call("diag_report", {report: {kind:"task_interrupted", reason:"restart_limit", restarts:10, task:{id:7, kind:"pi.run", conversationId:<root>}}})`; the inbox has a `TaskFaulted` notice titled `Work stopped after repeated crashes` whose body names `pi.run` and `10`.
    - `retry_continues_conversation`: with the hello fixture, a root context ending in a user message (submit while the mock answers 500 until retries end), then `retry_notice(id)`; the conversation gets the fixture's answer and the notice is gone.
    - `retry_other_kinds_invalid`: `retry_notice` on a `BudgetCap` notice is `Invalid`.
    - `one_notice_per_conversation_per_day`.
  - `inbox_test.dart` `task_faulted_has_retry`: the notice shows **Retry** (inside `TrustedFrame`) and **Dismiss**; **Retry** calls `retryNotice(id)`; an `invalid` error shows its message.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test retry` and `cd ui && flutter test test/inbox_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement it.** Regenerate frb.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js ui && git commit -m "feat: faulted work shows in the Inbox with Retry"`.

### Task 13: Tool views from the built-ins' manifests to the UI

**Files:**
- Modify: `runtime-js/build.mjs` (writes `dist/tool-views.json`), each built-in's `package.json` (views from Tasks 7–9; `fs-tools` declares `read`, `write`, `edit` with icon `file` and summary `{args.path}`), `ui-feed.ts` (tool results and slots carry `ext`, `ver` from `details._pidroid`), `ui/conversation.rs` (`FeedEntry`/`FeedSlot` accept `ext`, `ver`; `UiToolCall` and `UiSlot` gain them), `a2ui.rs` (`TOOL_VIEWS`, `tool_views()`), `ui/app.rs`, `ui/api/{mod,types}.rs`, `ui/lib/gateway/*.dart`
- Test: `core/pidroid-core/tests/tool_views.rs` (`[[test]]`, test-hooks), `ui/conversation.rs` unit tests, `runtime-js/test/ui-feed.test.mjs`

**Interfaces:**
- Produces:

```rust
pub struct UiToolView { pub ext: String, pub ver: String, pub tool: String, pub display_name: String, pub icon: String, pub summary: String, pub components_json: Option<String> }
// UiToolCall and UiSlot gain: pub ext: Option<String>, pub ver: Option<String>
impl App { pub fn tool_views(&self) -> Arc<Vec<UiToolView>>; }   // parsed once from the embedded dist/tool-views.json
```

```dart
Future<List<UiToolView>> toolViews();
```

- [ ] **Step 1: Write the failing tests.**
  - `tool_views.rs`: `embedded_views_valid` (every view's `components` passes `validate_components`, its icon is in the fixed set, and its summary placeholders start `args.` or `details.`); `write_row_carries_stamp` (the tool-write turn's `Tool` item has `ext == Some("fs-tools")` and `ver == Some("1.0.0")`).
  - `ui-feed.test.mjs` `stamp_lifted`: a tool result with `details._pidroid` yields `ext` and `ver` on the entry.
  - `ui/conversation.rs` `slot_carries_stamp`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm test && npm run build && cd ../core && cargo test -p pidroid-core --features test-hooks --test tool_views --lib ui::conversation`. Expected: FAIL.
- [ ] **Step 3: Implement it.** Regenerate frb.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js ui && git commit -m "feat: built-in tool views embedded, validated, and joined to stamped rows"`.

### Task 14: Chat in Flutter: inline surfaces, tool views, Pin to Home, the frame height cap and the conformance fixtures

**Files:**
- Create: `ui/lib/conversation/inline_surface.dart`, `ui/lib/conversation/tool_view.dart`, `ui/test/inline_surface_test.dart`, `ui/test/tool_view_test.dart`, `ui/test/a2ui_conformance_test.dart`, `ui/test/agent_frame_test.dart`
- Modify: `ui/lib/agent_frame.dart` (height cap), `ui/lib/home/surface_view.dart` (takes wire messages as well as a stored surface), `ui/lib/conversation/{conversation_page,tool_row,overlay}.dart`, `ui/test/fake_gateway.dart` (or wherever the fake lives)

**Interfaces:**
- Consumes: `UiToolCall.details_json` with `messages`/`surfaceIds` (Task 5); `Gateway.toolViews()` (Task 13); `Gateway.pinSurface(UiSurfaceInput{…, surfaceKey, conversationId})` (Task 3).
- Produces:

```dart
/// The surfaces of a conversation: for each surfaceId, the latest render_ui call that created it.
Map<String, String> latestSurfaceCalls(UiConversation conv);         // surfaceId -> call_id
class InlineSurface extends StatefulWidget {                           // one surface from one call's messages, in an AgentContentFrame, with a Pin button outside the frame
  const InlineSurface({super.key, required this.surfaceId, required this.messages, required this.conversationId, required this.gateway});
}
UiSurfaceInput pinInput(SurfaceModel model, String surfaceId, String conversationId);   // current components and data model (edits included)
String renderSummary(String pattern, Object? args, Object? details); // the summary rule (Global Constraints)
class ToolViewSurface extends StatelessWidget { const ToolViewSurface({super.key, required this.view, required this.call, required this.status}); }
```

- **Rows:**
  - A `render_ui` row whose call is the latest for each of its surfaces shows an `InlineSurface` per surface id. An older call shows the line `Replaced below` instead. A `render_ui` error row stays a fallback row.
  - Rows with a view show its `display_name`, its icon and the `renderSummary` line. Their `components` (if any) render in a `ToolViewSurface` inside an `AgentContentFrame`, in place of the collapsed output, which stays under "Details".
- **Pin:** the **Pin to Home** button sits below the frame, in PiDroid chrome. It calls `pinSurface`, then shows the snackbar `Pinned to Home`. A component Rust refuses shows the error message.
- **Height cap** (1c carry-over, before actions are forwarded in Task 16): `AgentContentFrame` constrains its child to the cap in Global Constraints and scrolls inside it. The frame's border and the trusted chrome around it stay on screen.

- [ ] **Step 1: Write the failing tests.**
  - `a2ui_conformance_test.dart`: for each `core/schema/a2ui/fixtures/*.json`, render `messages` in an `InlineSurface`; no `BrokenSurface`; every `expectText` string is found; goldens for `form_action` and `card_icon` (`goldens/fixture_<name>.png`).
  - `inline_surface_test.dart`: `latest_call_wins` (two calls for `main`: the first row shows `Replaced below`); `pin_sends_current_state` (type into a `TextField` bound to `/name`, tap **Pin to Home**: `pinSurface` gets `surfaceKey: 'main'`, the conversation id and data containing the typed text); `pin_button_outside_frame` (the button has no `AgentContentFrame` ancestor).
  - `tool_view_test.dart`: `summary_pattern` (`{args.url}` with args `{url: "https://x"}` gives `https://x`; a missing key gives empty text; 300 characters are cut to 120); `view_renders_details` (the web-fetch view shows `200` and `text/html`); `own_extension_view_wins`; `no_view_falls_back`.
  - `agent_frame_test.dart` `frame_caps_height`: a 3,000 dp child on an 800 dp screen gives a frame ≤ 480 dp tall whose bottom border is visible, and the child scrolls.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd ui && flutter test`. Expected: FAIL.
- [ ] **Step 3: Implement it.** Generate the goldens with `--update-goldens` once right, and commit them.
- [ ] **Step 4: Verify.** Run `cd ui && flutter test && flutter analyze`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add ui && git commit -m "feat: inline render_ui surfaces, tool views, Pin to Home and capped agent boxes"`.

### Task 15: Media and links in surfaces: `Image`, `Video`, `AudioPlayer` through Rust, `openUrl` through `link:<origin>`, upstream `DateTimeInput`

Owner decision (2026-11-27): media come back, but Flutter never fetches anything itself.

- **Media sources:** a VFS path (`/files`, `/inbox`, `/resources`, `/shared`, `/workspace`), read by Rust under normal fs grants, or an `http(s)` URL fetched by Rust egress (`net:` grants, SSRF filter, redirects re-checked).
- **Transport:** Rust stages each source as a file in the app cache, and Flutter shows that local file: `Image.file`, or `VideoPlayerController.file` for video and audio. a2ui_flutter's `Video` and `AudioPlayer` both use its `MediaPlayer`, built on `video_player` (already a dependency through a2ui_flutter). That player only accepts `http(s)` URLs, so PiDroid keeps a copy of it that takes a staged file (Apache-2.0 header kept). No new audio package is needed.
- **No prompt:** media loading never asks (spec §7.3: "renderer fetches never prompt"). A refused source shows a placeholder naming the origin or path, and the broker's refusal adds the usual `CapabilityRequired` notice. From that notice, 1c's Inbox can grant the capability for 1 hour or always.
- **`DateTimeInput`** is the upstream component, picker included (owner: a constrained component). *Checked in a2ui_flutter 0.5.0:* `_pick` shows Material's `DatePickerDialog`/`TimePickerDialog` with no agent text (no `helpText`, label or button text is passed). Only the initial date and the min/max range come from the agent. The dialog opens on the root navigator, so it covers the whole screen, trusted chrome included. Accepted per owner (1d-R11).
- **`openUrl`**, from a surface function call, needs the new capability **`link:<origin>`**: ask by default, with grants Once, 1 h or Always per origin, like `net:`. Only `http` and `https` URLs are accepted. The trusted card shows the exact URL and that it opens in another app. On allow, Rust calls the device provider's `intents.open`, and Kotlin opens the URL with an explicit, safe `ACTION_VIEW` (`CATEGORY_BROWSABLE`, no `FLAG_GRANT_*`, a scheme check, through the background-notification fallback of Task 9).
- **The device built-in's `open_url` tool** declares `{kind: "link", origin, url}` instead of `device:intents.open`, so both paths share one capability. `device:intents.open` stays in the schema, unused in 1d.

**Files:**
- Create: `ui/lib/media/{pidroid_image,pidroid_media_player}.dart`, `ui/lib/trusted/link_card.dart`, `core/pidroid-core/src/media.rs`, `core/pidroid-core/tests/media.rs`, `core/pidroid-core/tests/link.rs` (both `[[test]]`, test-hooks), `ui/test/media_test.dart`, `ui/test/link_card_test.dart`
- Modify:
  - `core/schema/capabilities.schema.json` (`LinkRequest {kind: "link", origin, url}`, card template `Open {url} in another app`; regenerate the types);
  - `broker/capability.rs` (`Capability::Link { origin }`, default ask, card fields `origin`, `url`);
  - `agent.rs` and `app.rs` (`AgentConfig::cache_dir`; 1b already points `TMPDIR` at the app cache, so Android passes `cacheDir` and tests a tempdir);
  - `device.rs` and `builtins/device/index.ts` (`open_url` declares `link`; `intents.open` accepts `http(s)` only);
  - `ui/app.rs`, `ui/api/{mod,types}.rs`;
  - `ui/lib/catalog.dart` (Image, Video, AudioPlayer get the PiDroid builders; the `DateTimeInput` override is removed; `openUrl` is set);
  - `ui/lib/gateway/*.dart`;
  - `core/schema/a2ui/pruned.json` (emptied, Task 3);
  - `builtins/a2ui/catalog.ts` (`PIDROID_NOTES`);
  - `ui/test/catalog_test.dart`.

**Interfaces:**
- Produces:

```rust
// media.rs
pub enum MediaKind { Image, Video, Audio }
pub struct StagedMedia { pub path: PathBuf, pub mime: String, pub bytes: u64 }
/// `src` is an absolute VFS path or an http(s) URL. Authorizes (no call, no lease, never parks), reads or fetches,
/// checks the type (image/* | video/* | audio/*, by Content-Type or file extension) and the cap, and writes
/// <cache>/media/<sha256(src)>.<ext>. A staged file younger than 10 min is reused.
pub async fn stage(agent: &Agent, src: &str, kind: MediaKind) -> Result<StagedMedia, MediaError>;
pub enum MediaError { Refused(String /* capability */), TooLarge, WrongType(String), Failed(String) }
// caps (proposal): image 16 MiB, video/audio 64 MiB; at most 4 stages at once; cache ≤ 512 MiB, oldest files evicted
```

```rust
// ui/api/types.rs
pub struct UiMedia { pub path: String, pub mime: String }
pub struct UiLinkCheck { pub status: String /* "opened" | "ask" | "denied" */, pub token: Option<String>, pub origin: String, pub url: String }
impl App {
    pub async fn media(&self, src: &str, kind: MediaKind) -> Result<UiMedia, AppError>;   // Refused -> AppError code "refused", message = the capability
    pub async fn open_link(&self, url: &str) -> Result<UiLinkCheck, AppError>;            // http(s), ≤ 8 KiB; "ask" returns a token kept 5 min in memory
    pub async fn answer_link(&self, token: &str, allow: bool, scope: UiScope) -> Result<(), AppError>;
    // allow: Once opens without a grant; OneHour/Always mint an allow grant on link:<origin> (Target::Any) and open;
    // deny with OneHour/Always mints a capability-wide deny. Answers are audited like approval answers.
}
```

```dart
class PidroidImage extends StatefulWidget { const PidroidImage({super.key, required this.src, required this.gateway, this.description, this.fit}); }
// Image.file(..., cacheWidth: min(2048, 2 × the laid-out width)), so an image bomb is never decoded at full size
class PidroidMediaPlayer extends StatefulWidget { const PidroidMediaPlayer({super.key, required this.src, required this.gateway, required this.kind, this.posterSrc}); }
class LinkCard extends StatelessWidget { const LinkCard({super.key, required this.check, required this.onAnswer}); }   // in TrustedFrame: origin bold first line, the full URL selectable, "Opens in another app", Once / 1 hour / Always, Open / Don't open
```

- **Placeholders** (exact): `Not allowed to load media from <origin>. Allow it in the Inbox.`; `<path> is not readable.`; `Too large to show.`; `Can't show this media.`
- **`PIDROID_NOTES`** gains (exact): `\nImage, Video and AudioPlayer take an https URL or a PiDroid file path (/files/…, /inbox/…, /resources/…, /shared/…, /workspace/…). PiDroid loads them only from origins and folders the user allowed; otherwise a placeholder shows.\nopenUrl asks the user before it opens an http(s) link in another app.`

- [ ] **Step 1: Write the failing tests.**
  - `media.rs`:
    - `granted_url_staged`: with an always-grant on the mock origin, `media(url, Image)` returns a file under `<cache>/media/` with the served bytes.
    - `ungranted_origin_no_egress` (spec §10, "surface image beacons"): with no grant, `media` is `Refused("net:<origin>")`, the mock records **no** request, no approval is created, and one `CapabilityRequired` notice exists.
    - `vfs_path_staged_with_fs_grants`: `/files/pic.png` is staged; `/shared/t/x.png`, with no tree, is refused.
    - `private_address_blocked`: a granted hostname resolving to `10.0.0.1` gives `Failed` with `SsrfBlocked`.
    - `caps_and_types`: a 17 MiB image is `TooLarge`; `text/html` served as an image is `WrongType`.
    - `cache_evicts_oldest`: with a test cap of 1 MiB, the oldest staged file is removed.
  - `tests/link.rs` (`[[test]]`, test-hooks, with `RecordingDevice`):
    - `ask_then_once_opens_without_grant`;
    - `always_grant_opens_directly_next_time` (the second `open_link` returns `opened`, one device call each);
    - `non_http_refused` (`intent://…`, `javascript:…` and `file:///…` are `Invalid`, with no device call);
    - `expired_token_refused`;
    - `tool_open_url_uses_link` (the `open_url` tool's card shows capability `link:<origin>` and the URL).
  - `media_test.dart`, with a fake gateway serving a file from the test assets:
    - `image_from_staged_file`;
    - `refused_shows_placeholder` (the exact text);
    - `never_fetches` (the 1c `HttpOverrides` that fails the test on any request stays green with `http` sources);
    - `video_uses_file_controller` (the player gets a `file` data source).
  - `link_card_test.dart`:
    - `card_shows_full_url` (a 2,000-character URL is shown in full, with the origin bold on the first line);
    - `once_opens` (`openUrl` from a surface `Button` calls `openLink`, and an `ask` answer shows the card inside `TrustedFrame`; **Open** with Once calls `answerLink(token, true, once)`).
  - `catalog_test.dart` `upstream_date_time_input`: the catalog's `DateTimeInput` builder is upstream's, and tapping it opens a `DatePickerDialog`.
  - Task 5's `a2ui.test.mjs` `media_rules_in_skill`: `guidelines.md` contains the new `PIDROID_NOTES` lines, and `components.md` lists `Image(`, `Video(`, `AudioPlayer(` and `DateTimeInput(`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test media --test link`, then `cd ../ui && flutter test test/media_test.dart test/link_card_test.dart test/catalog_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement it.** Regenerate frb. Rebuild runtime-js so the skill files and `dist/a2ui-catalog.json` include the media components and `openUrl`.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js ui && git commit -m "feat: media in surfaces through Rust, openUrl behind link:<origin>, upstream DateTimeInput"`.

### Task 16: A2UI actions become turns (inline surfaces, Home and tool views)

**Files:**
- Modify: `ui/app.rs` (`submit_action`), `ui/api/{mod,types}.rs`, `agent.rs` (`Agent::submit_action`), `harness-adapter.ts` and `entry.ts` (`submitAction`), `ui-feed.ts` (shapes `pidroid.ui-action` entries), `builtins/a2ui/index.ts` (the action input), `ui/lib/home/surface_view.dart`, `ui/lib/conversation/{inline_surface,tool_view}.dart`, `ui/lib/gateway/*.dart`
- Test: `core/pidroid-core/tests/actions.rs` (`[[test]]`, test-hooks), `ui/test/actions_test.dart`, `runtime-js/test/ui-feed.test.mjs`

**Interfaces:**
- Produces:

```rust
pub struct UiAction { pub surface_key: String, pub conversation_id: Option<String>, pub name: String, pub context_json: String }
impl App { pub async fn submit_action(&self, a: UiAction) -> Result<SubmitOutcome, AppError>; }
// checks the caps; conversation: the given one, else the selected one, else root; request id "act_" + 16 random hex
```

```ts
submitAction(conversationId: string, action: { surfaceId: string; name: string; context: JsonObject }, requestId: string): Promise<SubmitOutcome>;
// input: {type:"input", content: "[UI action] <name> on surface <surfaceId>: <context JSON>", entry: {kind: "pidroid.ui-action", data: {surfaceId, name}}}
// ui-feed: a pidroid.ui-action entry is a user item with text "Action: <name>"
```

- **Dart:** each `MessageProcessor` (Home `SurfaceView`, `InlineSurface`, `ToolViewSurface`) forwards its outbound `action` messages to `gateway.sendAction`. Home actions use the row's `conversationId`; inline ones use their conversation's id. A tool view's action uses the surface key `tool:<callId>`. Errors show a snackbar. Function calls stay in the renderer (1c).

- [ ] **Step 1: Write the failing tests.**
  - `actions.rs`: `action_starts_turn` (a `submit_action` with name `save` and context `{"n":1}`; the mock's request carries the user text `[UI action] save on surface main: {"n":1}`; the feed shows `Action: save`); `action_caps` (129-byte name, a 17 KiB context and a context that is an array are each `Invalid`); `home_action_goes_to_its_conversation` (a surface pinned with conversation B: an action with `conversation_id` B runs in B while A is selected).
  - `actions_test.dart`: `home_button_sends_action` (a pinned fixture `form_action` surface: tapping its button calls `sendAction` with its surface key, name and context); `inline_button_sends_action`; `action_error_shown`.
  - `ui-feed.test.mjs` `ui_action_entry_shaped`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm test && npm run build && cd ../core && cargo test -p pidroid-core --features test-hooks --test actions`, then `cd ../ui && flutter test test/actions_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement it.** Regenerate frb.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js ui && git commit -m "feat: A2UI actions from Home, inline surfaces and tool views start turns"`.

### Task 17: Chat in Flutter: the conversation list, attachments in the composer and the composer fixes

**Files:**
- Create: `ui/lib/conversation/conversation_list_page.dart`, `ui/test/conversation_list_test.dart`, `ui/test/composer_test.dart`
- Modify: `ui/lib/shell.dart` (Chat: list ↔ conversation; the shell owns the composer's controller and pending attachments; routes `share:` and `chat:<id>`), `ui/lib/composer.dart`, `ui/lib/host.dart` (`pickAttachments`), `ui/app.rs` and `ui/api/mod.rs` (`submit` returns `UiSubmitResult`), `ui/lib/gateway/*.dart`

**Interfaces:**
- Consumes: `Gateway.{conversations, newConversation, openConversation, setConversationMeta, importAttachment, submit}` (Tasks 10, 11).
- Produces:

```rust
pub enum UiSubmitStatus { Answered, Parked, Failed }
pub struct UiSubmitResult { pub status: UiSubmitStatus, pub error: Option<String> }
// submit: an "Unanswered: …" runtime error (the input was admitted, then the run failed) is Ok(Failed, error); anything thrown means nothing was admitted
```

```dart
class ComposerState { final TextEditingController text; final List<StagedAttachment> attachments; }   // owned by the shell; survives tab switches
class StagedAttachment { final String name; final String vfsPath; final String mime; }
class Composer extends StatefulWidget { const Composer({super.key, required this.state, required this.onSend, required this.onAttach}); }
class ConversationListPage extends StatefulWidget { const ConversationListPage({super.key, required this.gateway, required this.onOpen}); }
```

- **List:** a search field that filters titles client-side, case-insensitively; rows show the title, the relative updated time and a pin icon; a long press opens **Rename** and **Pin**/**Unpin**; a **New conversation** FAB. In Chat, the conversation's app bar has a back arrow to the list and the title.
- **Composer:**
  - an attach button (`tooltip` `Attach`) and removable chips for staged files;
  - text and attachments are cleared only when `submit` returns. A thrown error puts them back unless something new was typed meanwhile; `Failed` shows the snackbar `The turn failed: <error>` and puts nothing back, so no duplicate (1c carry-over);
  - the controller lives in the shell, so text survives a visit to Settings (1c carry-over).
- **Share-in route:** `share:<json>` opens Chat on the selected conversation with the text and files staged (each imported through `importAttachment("shared", …)` first). Nothing is sent until the user taps Send.

- [ ] **Step 1: Write the failing tests.**
  - `composer_test.dart`:
    - `failed_turn_does_not_restore` (submit returns `Failed`: the field stays empty and the snackbar shows);
    - `refusal_restores` (a thrown `not_running` puts the text back);
    - `text_survives_settings` (type, switch to Settings and back: the text is there);
    - `attachments_sent_and_cleared` (stage two; send calls `submit(text, [paths])`; the chips are gone).
  - `conversation_list_test.dart`:
    - `search_filters`;
    - `new_conversation_opens_it`;
    - `rename_calls_meta`;
    - `pinned_first`.
  - `shell_test.dart`:
    - `share_route_stages`: `share:{"text":"hi","files":[{name,path,mime}]}` stages one chip and the text, with no submit.
    - `chat_route_opens_conversation` (completes Task 9's test).
- [ ] **Step 2: Run them and confirm they fail.** Run `cd ui && flutter test`. Expected: FAIL.
- [ ] **Step 3: Implement it.** Regenerate frb for `UiSubmitResult`.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core ui && git commit -m "feat: conversation list, composer attachments and share-in; no duplicate after a failed turn"`.

### Task 18: Emulator UI test, device checklist and records

**Files:**
- Modify: `ui/integration_test/app_test.dart`, `ui/android/app/src/debug/java/app/pidroid/debug/MockServer.kt` (scripted `render_ui` and `grep` responses: a request whose body contains `pidroid-render-ui` or `pidroid-grep` with no `tool_result` gets `anthropic_render_ui.sse` or `anthropic_tool_grep.sse`), `ui/android/app/build.gradle.kts` (the two fixtures join the debug assets), `ui/android/README.md` (owner Pixel checklist), this plan's Rulings

**Interfaces:**
- Consumes: everything above; the 1c `ui` suite protocol.

- [ ] **Step 1: Extend the `ui` suite** with these tests after the six from 1c, in order:
  1. `render_ui_inline_and_pin`: send `pidroid-render-ui please`; Chat shows the fixture surface's text within 20 s; tap **Pin to Home**; Home shows it.
  2. `home_action_starts_turn`: tap the pinned surface's button; Chat shows `Action: save` within 10 s.
  3. `new_conversation_isolated`: from the list, **New conversation**; send `pidroid-grep please`; the `grep` row shows its view summary; back in the list there are two rows; the first conversation still shows its own entries.
  4. `instructions_saved`: Settings → Instructions, save `Be brief.`, reopen: it reads `Be brief.`
- [ ] **Step 2: Run it.** Run `scripts/emulator-selftest.sh ui`. Expected: `SELFTEST DONE passed=10 failed=0 expected=10`. Fix only what the run shows; any product defect gets its own failing widget or Rust test first, in the task that owns the code.
- [ ] **Step 3: Run the device suites.** Run `scripts/emulator-selftest.sh all`. Expected: no failures, and `device` and `notify` included.
- [ ] **Step 4: Record.** Add these to the owner's Pixel checklist in `ui/android/README.md`:
  - sharing a photo into PiDroid stages it, and a real-key turn describes it;
  - `share` from a turn opens the chooser in the foreground, and posts a notification when the approval was answered from the lock screen;
  - an agent notification opens its conversation;
  - the approval summary does not alert again after a swipe;
  - the composer keeps text across Settings.

  Record the bundle size and boot time after Task 5 in Rulings (1d-R9).
- [ ] **Step 5: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 6: Commit.** Run `git add ui scripts docs && git commit -m "test: emulator UI test for built-ins, conversations and actions; device checklist"`.

---

## Rulings and spec interpretations

These are rulings made while writing this plan. Each says what it costs if wrong.

- **1d-R1 (A2UI skill, Express; owner 2026-11-27).**
  - The A2UI instructions are a skill read on demand, not a prompt section.
  - The SDK splits only into `a2ui-core` (`generateCoreSkill`, the overall rules) and one catalog skill (`generateCatalogSkill`). There is no per-component or per-group option, so the build splits the catalog skill along its own `## ` sections into `components.md`, `functions.md` and `guidelines.md`.
  - `CORE_PATCHES` holds exact text patches for Express base rules that name pruned components; it is empty while nothing is pruned, and its test fails if an SDK upgrade moves a patched text.
  - *Cost: a UI turn spends one or more `read` calls first.*
- **1d-R2 (self-contained `render_ui`).** Every call creates its surfaces in full; the latest call per `surfaceId` is shown, and earlier rows say `Replaced below`. Equivalent to the spec's replay in transcript order when calls are self-contained. *Cost: an update resends the whole surface.*
- **1d-R3 (media through Rust; owner 2026-11-27).**
  - Nothing is pruned.
  - Media load only through Rust: fs grants for VFS paths, and egress for URLs (`net:` grants, SSRF filter). They are staged as cache files that Flutter plays or shows, and a refusal never prompts.
  - `openUrl` goes behind `link:<origin>`.
  - *Cost: a video downloads in full (≤ 64 MiB) before it plays.*
- **1d-R4 (conversation list in `pidroid:db`; first-line titles).** Meta is display data from the runtime, kept in the conversation-meta namespace; titles come from the first user line, not a model call. *Cost: plainer titles; a model-written title (through `pidroid:model`) is a small follow-up.*
- **1d-R5 (device minimal).** `share`, `intents.open` (http(s) only, as `link:<origin>`) and `notify.post` only; agent notifications have no action buttons; background starts become a notification the user taps. *Cost: agent-defined notification actions wait.*
- **1d-R6 (`/resources` mount, `fs:/resources:read` allow; owner-approved).**
  - One read-only mount holds the bundled docs, examples, skills and package sources (`.map` files excluded).
  - It is embedded as a gzip tar, because native libraries are stored uncompressed in the APK, and unpacked only when its digest changes.
  - Measured 2026-11-27: about 7.2 MB uncompressed; Task 4 records the APK delta and the unpack time here: *(filled by Task 4)*.
  - *Cost: a larger APK and a one-off unpack after each update.*
- **1d-R7 (no model picker).** v1 has one configured model; the picker arrives with a second model (Phase 3 or the custom-provider follow-up). *Cost: spec §7.6's "visible model picker" waits.*
- **1d-R8 (height cap, not a label).** Agent boxes are capped at `min(560 dp, 60 %)` with inner scrolling, so a box's border is always on screen before actions are forwarded. *Cost: tall surfaces scroll inside their box.*
- **1d-R9 (`Intl`).** The en-US polyfill stays; FormatJS only on a concrete failure (owner, 2026-11-26). Task 5 records the audit counts here: *(filled by Task 5)*.
- **1d-R11 (`DateTimeInput` picker; owner-accepted).** The upstream picker dialogs show no agent text, only agent-chosen dates and a range; they cover the whole screen while open. *Cost: a surface can open a full-screen Material picker over trusted chrome; the user closes it.*
- **1d-R12 (`link:<origin>`).** One capability for opening links from the `open_url` tool and from surfaces, http(s) only; `device:intents.open` is left unused. *Cost: mailto/tel/geo links wait for a vetted-scheme list.*
- **1d-R10 (stamp key).** The `{ext, ver}` stamp lives in `details._pidroid`. *Cost: a tool's own `_pidroid` key would be overwritten (none exist).*

## Owner questions

None open. Recorded for a later owner discussion (not 1d):

- **Direct media links in Flutter.** Letting `Video`/`AudioPlayer` (and maybe `Image`) stream `http(s)` URLs themselves would save the download-then-play wait. It would need protections that Rust egress gives today:
  - the same `net:` grant check before any request, with no prompt;
  - SSRF protection on the resolved IP, which Flutter's and ExoPlayer's network stacks do not do, so it would need a proxy or a Rust resolver hook;
  - redirect re-checks per hop;
  - no cookies or credentials;
  - audit rows;
  - size and rate caps;
  - and a way to keep players from beaconing (a fetch only after a user tap, for example).

## Later plans

- **Phase 2** (unchanged entry conditions, plus nothing new: no 1d built-in brings untrusted JS into the runtime): the loader takes over `build.mjs`'s per-extension module binding and tool-view collection; skills and mcp-http built-ins; `docs/skills.md` and `docs/codemode.md` lose their Phase 2 notes.
- **Follow-ups:** egress-backed media in surfaces; model-written conversation titles; agent notification actions; a model picker; Express if spike 3.3 favours it.
