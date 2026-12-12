# PiDroid v2 Phase 1d (pidroid:* Modules and v1 Built-ins) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add the `pidroid:*` host modules (`surface`, `device`) with per-extension instances, the v1 built-in extensions (a2ui, fs-search, web-fetch, conversation-meta, user-instructions, attachments, device, plus the agent docs the owner added), and the plan 1c carry-overs: inline `render_ui` surfaces, tool views, Pin to Home, A2UI actions as turns, multiple conversations, faulted-task Retry, A2UI conformance fixtures and the conversation UX fixes.

**Architecture:**

- **Built-ins are bundled standard Pi Durable extensions** (spec §7.7, OD-21). Each lives in `runtime-js/src/builtins/<name>/` with an `index.ts` (`defineExtension`) and a `package.json` with the spec's `"pidroid"` key (OD-23). The Phase 2 loader does not exist yet, so `build.mjs` plays its part at build time: an esbuild plugin gives each built-in its **own instance** of every `pidroid:*` module, tagged with the extension's name (spec §7.2), and collects the built-ins' `pidroid.toolViews` into one JSON file that Rust embeds.
- **Rust is still the only boundary.** Each `pidroid:*` module is a thin JS wrapper over host functions (`surface_update`, `device_call`). Rust authorizes every call against grants (`surface:write`, `device:<op>`). Built-ins that call the model use Pi Durable's own `api.models`, which goes through Rust egress. Extension state lives in Pi Durable documents (`defineDoc`). The extension name in each call is used for audit only (spec §7.3 "No per-extension enforcement").
- **The UI stays a viewer.** New data (the conversation list, tool views, inline surfaces) reaches Flutter through `App` watches, as in 1c. Inline surfaces render from the transcript (`render_ui` details). Pins, actions, attachments and retries are UI→Rust calls that Rust checks, then hands to the runtime.

**Tech Stack:** Rust 1.97.0 core (1a–1c), new crates `flate2`, `globset` (fs-search globs), `image` and `html2text` (both only in the converter crate `core/convert`, run in a separate process, Tasks 8b and 11b) and `wait-timeout`, Dart dev `pigeon` (Global Constraints); runtime-js on Pi Durable 1.6.1, pi-ai 1.6.1, chord 1.6.1 (all `@earendil-works/*` at 1.6.1 after Task U), `@a2ui/agent` 0.2.1 with `@a2ui/web_core` 0.16.1 (already in the lockfile); Flutter 3.50.1, `a2ui_flutter` 0.5.0, `a2ui_core` 0.9.0; Kotlin 2.4.21 with Jetpack (`androidx.core` `FileProvider`, `androidx.activity` result contracts); runcloud CLI 0.2.232.

**Spec:** [`docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`](../specs/2026-11-24-pidroid-v2-architecture-design.md). Read §6.3, §7.2 (`pidroid:*`), §7.3 (capabilities, approvals, UI→core messages), §7.4 (Home surfaces, VFS), §7.6, §7.7, §7.9, §10, §11 Phase 1 and Appendix B.

**Inputs:**

- Plans [1a](2026-11-25-pidroid-v2-phase1a-core-foundation.md), [1b](2026-11-26-pidroid-v2-phase1b-android-host.md), [1c](2026-11-26-pidroid-v2-phase1c-flutter-shell.md) and their rulings ([1a](2026-11-26-pidroid-v2-phase1a-rulings.md), [1b](2026-11-26-pidroid-v2-phase1b-rulings.md), [1c](2026-11-27-pidroid-v2-phase1c-rulings.md)). The 1c "Carried into plan 1d" list is binding scope; 1a ruling R-b (`pidroid:db` moved here) and R-d (Ruling 9 `Intl` revisit) too.
- `CLAUDE.md`: no migration code, the dependency policy, runcloud CLI, API 36 emulator.
- The coordinator's research note on agent docs and A2UI prompts (`agent-docs-research.md`, 2026-11-27), whose exact names and wording are copied into Tasks 4 and 5.
- The [pre-flight scan](../../../.superpowers/sdd/2026-11-27-pidroid-v2-phase1d-builtins/preflight.md) (P1–P25, F1–F18, O1–O5, E1–E3) and the controller's rulings G1–G3 in that directory's `progress.md`.

## Preflight rulings (2026-11-27, applied to this text)

- **G1 (accept every suggested ruling in preflight.md).** Each is in the task that owns the code:
  - **Pairs:** P5 (frb and Dart for `UiSurfaceInput`, Task 3); P6 (action keys, Task 16); P8 (`build.mjs` order, Task 4); P11 (device views, Task 9); P12 (`statusText`, Task 8); P13 (`open` moves to Task 15); P14 (Dart conversation gateway, Task 10); P18 (per-conversation Load earlier and test helpers, Task 10); P19 (`UiSubmitResult` replaces `UiSubmit`, Task 17).
  - **Security:** F1 (instructions outside the VFS, read-only to the runtime, Task 6); F2 and F3 (import sources, Task 11; share-in deferred to after v1); F4 (device card fields, Task 9); F5 (the `RunFailed` kind, Task 12); F7 and F8 (media sniffing and revocation, Task 15); F9 (the `chat:<id>` route, option a, Task 9); F10 (agent notifications, Task 9); F11 (park detection, Task 10); F12 (action framing and surface-update scope, Tasks 3, 16); F14 (titles, Task 10); F18 (a stateless `render_ui` processor, Task 5).
  - **Bounds and caps:** F13 (the stamp versus the 64 KiB cap, Tasks 5, 13); F15 (bounded `grep` and HTML conversion, Tasks 7, 8; HTML conversion reworked in Task 8b: the converter runs in a separate process killed after `CONVERT_TIMEOUT`).
  - **Pins:** F6 (`flate2 =1.1.11`; its `jsonschema` half is void, since the owner removed the Rust catalog check).
  - **Housekeeping:** the T1/T2/T3/T8/T9/T11/T12/T15/T16 row notes; E2 and E3 (measurement, Task 4); O4 (a simpler media cache, Task 15); the pins for `androidx.core` (Task 9) and `video_player` 2.14.1 (Task 15).
- **G2 (F16, F17, O5, P23).** Opening URLs uses the spec's capability `device:intents.open` with the URL as its target, on the one approval path (pending approvals, `ApprovalCard`, `answer_approval`): ask by default; `Once` is a lease; `1 hour`/`Always` grant the URL's origin. There is no `link:` capability, no token flow and no `LinkCard` (Task 15).
- **G3 (O1, O2, O3).**
  - The empty `pruned.json`/`CORE_PATCHES` mechanism and its tests are dropped; the catalog is the full basic v1 catalog with the upstream examples cut (Tasks 3, 5).
  - `picomatch` 4.0.7 did the globs at first (Task 7); the fs-search re-review moved glob matching to Rust (`globset`, `vfs/glob.rs`, linear time, F15) and removed `picomatch` (227c054).
  - `build.rs` packs the resources tar with `tar` + `flate2` (Task 4).

## Owner revisions (2026-11-27, after Tasks 1–3 were implemented)

Task R (`.superpowers/sdd/2026-11-27-pidroid-v2-phase1d-builtins/task-R-brief.md`) removes these from the implemented code. The tasks below no longer use them.

- **No `pidroid:model`.** Built-ins that call the model use Pi Durable's `api.models`, which goes through Rust egress.
- **No `pidroid:db`.** The `db:<namespace>` capability and the `db/ext/` databases go too. Extension state uses Pi Durable documents (`defineDoc`, scope `"conversation"` or `"session"`), and the conversation list is a session document (Task 10).
- **No Rust catalog check.** A2UI payloads are validated in the a2ui built-in with `@a2ui/agent`'s `validatePayload(catalogs, messages)` (Task 5). The Flutter renderer stays strict. Rust keeps its shape, size, depth and JSON Pointer limits, and `jsonschema` is no longer a dependency.
- **Kept:** the per-extension `pidroid:*` plugin (for `pidroid:surface` and `pidroid:device`), `installBuiltin`, the `_pidroid` stamp, `surfaces.db` v2 and `pidroid:surface`.

## Upstream cross-check (2026-11-27)

CLAUDE.md now says "Check upstream before building": use the latest published upstream docs and code, prefer upstream's capability or pattern, and cite it. Tasks 4–18 were re-checked against three reports, which cite the upstream files:
- `.superpowers/sdd/2026-11-27-pidroid-v2-phase1d-builtins/upstream-pi.md` (Pi Durable 1.6.1, pi-coding-agent 1.6.1);
- `upstream-a2ui.md` (`@a2ui/agent` 0.2.1, `@a2ui/web_core` 0.16.1, a2ui_core 0.9.0, a2ui_flutter 0.5.0, the a2ui repository);
- `upstream-android-flutter.md` (developer.android.com, Jetpack, pub.dev, frb 2.13.0).

Each change names its source in the task and is recorded as a ruling (1d-R17 to 1d-R31).

**Task U lands first** (`task-U-brief.md` in the same folder). It:
- upgrades every Pi package to 1.6.1 (tagged parks `{kind: "sleep" | "wait"}`, `Conversation.admit`, tagged `SignalState` and hook results);
- fixes `install.ts`'s park check;
- passes the device locale to the A2UI catalog;
- uses `processMessagesWithErrors` in `SurfaceView`;
- spikes upstream's `Modal` in a per-surface `Overlay`;
- adopts `NotificationCompat.setSilent` and `ApplicationStartInfo.wasForceStopped()`, and pins `androidx.core` 1.19.1;
- runs frb's async work on the core's tokio runtime.

Tasks 4–18 are written against those results and the 1.6.1 APIs.

## Scope decisions (made while writing this plan)

- **A2UI instructions are an on-demand skill, in Express** (owner, 2026-11-27). The system prompt only lists an `a2ui` skill. Its files are generated at build time by `@a2ui/agent`'s `SkillGenerator` from the basic v1 catalog (upstream examples cut), split into smaller reference files, and read from `/resources/skills/a2ui/` when the agent wants to draw UI. `render_ui` takes one Express `<a2ui>` block (spec §7.6) (1d-R1).
- **One catalog** (G3): `pidroidCatalog()` in `runtime-js/src/builtins/a2ui/catalog.ts` is the basic v1 catalog with its examples cut and PiDroid's notes added. Nothing is pruned.
- **Who validates A2UI** (owner, 2026-11-27):
  - The a2ui built-in validates agent payloads with `@a2ui/agent`'s `validatePayload` (Task 5).
  - The Flutter renderer keeps `ValidationConfig.strict`.
  - Rust checks only shape, size, nesting depth and JSON Pointers; there is no catalog schema in Rust.
  - `build.mjs` still writes `dist/a2ui-catalog.json`, for the drift tests only.
- **`render_ui` calls are self-contained.** Each call creates its surfaces in full; a later call with the same `surfaceId` replaces it. The UI shows each surface at its latest call (1d-R2).
- **Surface writes from the runtime** change only the data of pinned surfaces, addressed by the A2UI `surfaceId` they were pinned from, scoped to the calling conversation when known (F12; spec §7.4: "`surface:write` is only for extensions refreshing pinned data").
- **The conversation list lives in a Pi Durable session document** (owner, 2026-11-27), owned by conversation-meta. Titles are the first line of the first user message, cut to 60 characters; no model call (1d-R4).
- **Device v1 (minimal):** `share` (a VFS file or text, through a FileProvider `content://` URI), `intents.open` (any URI scheme, each open approved on a card showing the exact URI; Task 15, G2, owner 2026-11-27) and `notify.post` (title and text; tapping opens that conversation). Agent notifications have no custom action buttons; approval notifications stay as 1c built them. SAF folder grants exist since 1b. When the app is in the background, Android blocks activity starts, so `share` and `open` post a notification that the user taps instead (1d-R5).
- **Routes** (F9): an intent's route is `inbox` or `chat:<id>` (`^[A-Za-z0-9_-]{1,64}$`; it only selects a conversation). `share:` and `export:` are built inside the app, never read from an extra.
- **User instructions** (F1) live in `<data>/config/instructions.md`, written only by the trusted Settings page; the runtime can only read them.
- **Attachments** (the composer's pickers; share-in and `/inbox/shared/` are deferred to after v1, owner 2026-11-28) go through one Rust import into `/inbox/attachments/`, accepting only files Kotlin staged from other apps' `content://` URIs (F2, F3). Kotlin copies them byte for byte; every image decode runs in the isolated converter (`core/convert`, Task 11b). The runtime adds image references for images and a path line for every file; `image-budget` puts the images back into each request.
- **No model picker** in the composer: v1 has one configured model (1d-R7).
- **Media and links in surfaces** (owner, 2026-11-27; Task 15): `Image`, `Video` and `AudioPlayer` load VFS paths and `http(s)` URLs only through Rust (fs grants; egress with `net:` grants, the SSRF filter and redirect checks), staged as local files in the app cache. Flutter never fetches. `openUrl` asks through `device:intents.open` with the URL as target (G2). `DateTimeInput` is upstream's, picker included (1d-R3, 1d-R11).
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
- **Restore stays rarely used** (O12): nothing in this plan touches export or restore beyond adding `config/instructions.md` (Task 6).

### New dependencies

| Dependency | Version | Use |
|---|---|---|
| `@a2ui/web_core` (JS) | 0.16.1, made a **direct** dependency (it is already in the lockfile through `@a2ui/agent`) | `basicCatalog` from `@a2ui/web_core/catalogs/basic/v1` (Task 3) |
| `flate2` (Rust) | `=1.1.11`, default `miniz_oxide` backend; also a build-dependency, with `sha2` | packs (`build.rs`) and unpacks the resources archive (Task 4) |
| `globset` (Rust) | `=0.4.22` | fs-search globs, matched in Rust in linear time (`vfs/glob.rs`, `vfs_glob_match`); replaced JS `picomatch` 4.0.7 in the Task 7 re-review (227c054) |
| `androidx.core:core` (Kotlin) | 1.19.1, exact (Task U) | `FileProvider`, `ShareCompat`, `NotificationCompat` (Tasks 9, 15) |
| `image` (Rust) | `=0.25.10`; `default-features = false`, features `png`, `jpeg`, `gif`, `webp`, `bmp`; only in the converter crate `core/convert` (and a pidroid-core dev-dependency for test images), never linked into `libpidroid_core.so` (Task 11b, owner option A; `scripts/test.sh` checks) | image prepare for the host-backed `ImageProcessor` of pi-durable's `images/fit` (Tasks 11, 11b) |
| `pigeon` (Dart, dev) | 30.0.4 (flutter.dev) | the typed host channel (Task 11) |
| `video_player` (Dart) | 2.14.1 (matches `pubspec.lock`), made direct | the PiDroid media player, a copy of a2ui_flutter's `MediaPlayer` taking a staged file until upstream adds a source hook (Task 15) |
| `html2text` (Rust) | `=0.17.4` (html5ever 0.40.1 through it), only in the converter crate `core/convert` (Task 8b named it `core/html-text`; Task 11b renamed it; owner, 2026-11-27: plain established libraries, no hand-written HTML parsing). Replaced JS `html-to-text`, which Task 8 used first. | web-fetch's HTML→text, run in a separate process (desktop child, Android isolated service) |
| `wait-timeout` (Rust) | `=0.2.1` | waits for the desktop converter child with a deadline (Task 8b) |

### `pidroid:*` modules (spec §7.2, §7.7)

- **Names:** `pidroid:surface`, `pidroid:device`. Sources are in `runtime-js/src/pidroid/{surface,device}.ts`; each exports `bind(ext: string)`, which returns that extension's instance. There is no `pidroid:db` and no `pidroid:model` (owner, 2026-11-27):
  - **Extension state** goes in Pi Durable documents (`defineDoc`, scope `"conversation"` or `"session"`).
  - **Model calls** go through Pi Durable's `api.models`, which tools and hooks receive; Rust egress applies `model:<provider>`, the budget and the key placeholder on every request.
- **Per-extension instances:** the esbuild plugin (`runtime-js/build-plugin.mjs`, `pidroidModules({roots})`, used by `build.mjs` with root `src/builtins`) resolves `pidroid:<m>` imported from `<root>/<ext>/**` to a virtual module `export const { … } = bind("<ext>")` from `src/pidroid/<m>.ts`. Importing a `pidroid:*` module from anywhere else fails the build. `runtime-js/src/pidroid/modules.d.ts` declares each `module "pidroid:<m>"` for `tsc`.
- **Every `pidroid:*` host call** carries `ext` (the extension name) and, when made inside a tool call, `call` (that call's task id, from `callOf(context)`, ruling O9). Rust passes `ext` to `Broker::authorize` for audit and never enforces anything on it.
- **Extension names and versions** (each `package.json` has `"version": "1.0.0"`): `approvals`, `fs-tools`, `request-grant`, `a2ui`, `fs-search`, `web-fetch`, `conversation-meta`, `user-instructions`, `attachments`, `device`, `docs`.
- **Version stamp** (spec §7.6): `installBuiltin(registry, ext, version, extension)` wraps every tool of the extension so that its result `details` (and each `api.details()` update) is an object carrying `"_pidroid": {"ext": <name>, "ver": <version>}`. A tool whose details are not an object (or are absent) gets `{"value": <details>, "_pidroid": …}` (or only `_pidroid`).

### Caps (proposal)

| What | Cap | Over the cap |
|---|---|---|
| `surface_update` `value` JSON | 64 KiB; data after the update ≤ `MAX_SURFACE_BYTES` (256 KiB, 1c) | `LimitExceeded`, nothing changes |
| `render_ui` details (its wire messages) | `MAX_UI_JSON - 256` = 65,280 bytes, leaving room for the stamp (F13) | tool error `UI too large: …` |
| `grep` input | each line cut to 500 characters before matching; files over 1 MiB skipped (F15) | — |
| HTML converted by `web_fetch` | the whole body read, up to the call's `maxBytes` (default 1 MiB, max 4 MiB; owner, 2026-11-27: no separate HTML cap), in a separate process killed after `CONVERT_TIMEOUT` (3 s) (F15, Task 8b) | error result `This page is too complex to convert to text.` (timeout, crash, out of memory), `This page could not be converted to text.` (other failure) or `PiDroid was busy converting another file; try again.` (an earlier call held Android's converter until this one's deadline; final fix wave) |
| `notify.post` | title ≤ 100 chars, text ≤ 1,000 chars; 20 per rolling hour | `invalid` / `LimitExceeded` |
| `share` | a file ≤ 64 MiB under `/files`, `/workspace` or `/inbox`, or text ≤ 100 KB | `invalid` |
| `intents.open` / `openUrl` URI | ≤ 8 KiB; an absolute URI with any scheme (owner, 2026-11-27); no control or `card_unsafe` characters | `invalid` |
| Staged media (Task 15) | image 16 MiB, video/audio 64 MiB; sniffed type on an allowlist; 4 stages at once; media cache 512 MiB, oldest evicted | placeholder |
| Attachment import | ≤ 64 MiB per file; ≤ 8 attachments per submission | `invalid` / `LimitExceeded` |
| Images sent to the model | pi-durable `imageLimits(model)` (default 2000×2000, 4.5 MB of base64), applied by `fitImage` through the host `ImageProcessor` (Task 11); decoded only in the isolated converter (HEIF/AVIF: first by the platform's media service through `MediaMetadataRetriever`, ≤ 50 MP declared; refused on the desktop), killed after `PREPARE_TIMEOUT` (10 s); ≤ 8 MiB of base64 and ≤ 100 images per request (`image-budget`, oldest become path placeholders) (Task 11b) | omitted with upstream's note and a short reason; the path line stays |
| User instructions | 32 KiB (UTF-8) | `invalid` on save; the section cuts at 32 KiB |
| Conversation list pushed to Rust | 500 rows, title ≤ 200 bytes | more rows: `LimitExceeded`; titles cut |
| A2UI action from the UI | `name` ≤ 128 bytes; `context` a JSON object ≤ 16 KiB | `invalid` |
| `AgentContentFrame` height | `min(560 dp, 60 % of the screen height)`; taller content scrolls inside | — |

### Capabilities added or used (spec §7.3 table, unchanged defaults)

| Capability | Default | Used by |
|---|---|---|
| `model:<provider>` | allow for the configured provider | model requests through `api.models` (egress, unchanged from 1a) |
| `surface:write` | allow | `pidroid:surface`, `update_surface_data` |
| `device:share` | ask | `share` |
| `device:intents.open` | ask; args `{url}`, any scheme; `Once` is a lease; `1 hour`/`Always` grant the URL's origin for http(s) (`Target::Origin`) and the exact URI for any other scheme (G2; owner 2026-11-27) | `open_url` tool, surface `openUrl` (Task 15) |
| `device:notify.post` | allow | `notify` |
| `net:<origin>` | ask | `web_fetch` |
| `fs:/resources:read` | **allow (new; owner-approved 2026-11-27, 1d-R6)** | bundled docs, examples, skills and package sources; any other `fs:/resources:*` is denied ("anything not in the table is denied") |

- **Card fields for `device`** (spec §7.3: approvals bind concrete parameters shown to the user): `op`, then (for `intents.open`) `origin`, then `path`, `url`, `title` and `text` when present. `title` refuses `card_unsafe` characters; `text` is cut to 500 characters on the card (F4).

### Data directory additions

```text
<data>/db/surfaces.db            version 2 (Task 3)
<data>/vfs/resources/            unpacked from the embedded archive when its digest changes; not exported (Task 4)
<data>/config/instructions.md    the user's instructions; outside the VFS, exported with the user's data (Task 6, F1)
<data>/vfs/inbox/attachments/<conversation id>/<stamp>/<name>   imports (Task 11; per conversation and exported since plan 2a Task 0; share-in and /inbox/shared deferred to after v1)
```

`<stamp>` is `yyyymmdd-hhmmss-<4 random hex>`, in local time.

### Tool views (spec §7.6)

- **Declared** in a built-in's `package.json` under `pidroid.toolViews`: `{ "<tool>": { "displayName": string, "icon": Icon, "summary": string, "components"?: A2uiComponent[] } }`.
- **Icon** is one of `file`, `search`, `web`, `share`, `open`, `bell`, `ui`, `tool`.
- **`summary`** is a pattern whose `{args.<key>}` and `{details.<key>}` placeholders take top-level string or number values. It renders as plain text cut to 120 characters, and a missing key renders as empty.
- **`components`** is a flat A2UI v1.0 component list with one `root`, bound to the data model `{ "args": …, "details": …, "output": string, "status": string }`.
- **`build.mjs`** writes them all to `runtime-js/dist/tool-views.json` as `{ "<ext>@<ver>": { "<tool>": view } }`. `build.mjs` checks every `components` list with `validatePayload` (as a `createSurface` plus `updateComponents` payload for `pidroidCatalog()`) and fails the build on an error (spec: "validated against the catalog at install time"). Rust embeds the file and checks only shape and size.
- **Lookup** for a row stamped `{ext, ver}`: that extension's view for the tool. Otherwise, the view any built-in declares for that tool name. A view declared by the tool's own extension wins. Otherwise, the 1c fallback row.

### Notices added (copy, exact)

| Kind | Title | Body |
|---|---|---|
| `RunFailed` | `A reply was cut off` | per `runFailure.reason`, exact text in Task 12 |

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
| `agent.rs` | host fns `surface_update`, `device_call`, `ui_conversations`; the runtime calls for conversations, actions, attachments and retry; docs mount write (Tasks 2–12) |
| `a2ui.rs` | shape, size and depth checks, `apply_pointer` (Task 3, as left by Task R); tool views (Task 13) |
| `surfaces.rs` | version 2, `surface_key`, `conversation_id`, `update_data`, a change watch (Task 3) |
| `device.rs` | the `Device` trait, op validation, the rate cap, `RecordingDevice` (Task 9) |
| `resources.rs` | the embedded resources archive and `install_resources` (Task 4) |
| `broker/capability.rs`, `vfs/*` | `/resources` mount, device card fields (Tasks 4, 9) |
| `policy/mod.rs` | the `RunFailed` notice (Task 12) |
| `ui/app.rs`, `ui/conversation.rs`, `ui/api/{mod,types}.rs` | the new UI calls and watches |
| `jni/{mod,bridge}.rs` | `Device` over `HostBridge.deviceCall`; `importAttachment` (Tasks 9, 11) |

**`runtime-js/`:** `build.mjs` (plugin, tool views, A2UI artifacts); `src/pidroid/*.ts`; `src/builtins/<name>/{index.ts,package.json}` for each built-in; `src/builtins/install.ts`; `src/harness-adapter.ts`, `src/ui-feed.ts`, `src/entry.ts`; `agent-docs/**` and `scripts/resources.mjs` (Task 4).

**`core/schema/a2ui/`:** `fixtures/*.json` (Task 5).

**`ui/lib/`:** `composer.dart`, `shell.dart`, `agent_frame.dart`, `conversation/{conversation_page,conversation_list_page,tool_row,tool_view,inline_surface,overlay}.dart`, `home/{home_page,surface_view}.dart`, `inbox/inbox_page.dart`, `trusted/notice_card.dart`, `settings/instructions_page.dart`, `gateway/*.dart`, `host.dart`.

**`ui/android/app/src/main/`:** `java/app/pidroid/device/DeviceProvider.kt`, `java/app/pidroid/Attachments.kt`, `java/app/pidroid/core/HostBridge.kt`, `java/app/pidroid/core/Native.kt`, `java/app/pidroid/Routes.kt`, `HostChannel.kt`, `MainActivity.kt`, `notify/ApprovalNotifier.kt`, `res/xml/file_paths.xml`, `AndroidManifest.xml`.

---

### Task 1: `pidroid:*` module plumbing, `pidroid:db`, built-in installation and the version stamp

> **Status:** implemented; parts removed per owner (Task R, 2026-11-27). See "Owner revisions" above: the `pidroid:db` parts (`sql_open {namespace}`, `db:<namespace>`, `db/ext/`, `db.ts`, `pidroid_db.rs`) are removed; the plugin, `installBuiltin` and the stamp stay. The text below is the plan as executed.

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

- The `db:` check runs at `sql_open` only. A later revoke does not close handles already open; this is accepted and documented in the module doc (spec: `db:` is advisory).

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

> **Status:** implemented; parts removed per owner (Task R, 2026-11-27). See "Owner revisions" above: the whole task is removed; built-ins use Pi Durable's `api.models`. The text below is the plan as executed.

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

- The module doc says `model_check` is advisory: provider egress is allowed for the whole runtime, so JS can skip the check (spec §7.3, "no per-extension enforcement"). The Rust budget still applies to every request.

- [ ] **Step 1: Write the failing tests** (`pidroid_model.rs`, ScriptedServer with the hello fixture):
  - `complete_goes_through_egress`: `debug_call("agent", "debugModelComplete", …)` with `{messages:[{role:"user",text:"hi"}]}`; it returns the fixture's text; the mock recorded one request whose `x-api-key` is `test-key` (Rust injected it); `ModelBudget::status().requests` grew by 1.
  - `other_provider_denied`: `model_check {provider:"openai", ext:"t"}` rejects `CapabilityDenied`.
  - `max_tokens_bounds`: `maxTokens: 0` and `5000` reject with `invalid` before any request.
  - Update `tests/approvals.rs` `no_host_fn_answers_approvals` for the new host-table entry.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm run build && cd ../core && cargo test -p pidroid-core --features test-hooks --test pidroid_model --test approvals`. Expected: FAIL.
- [ ] **Step 3: Implement it.** `complete` calls `model_check` first, then makes one non-streaming request through pi-ai with the boot model and auth (the placeholder; Rust egress swaps it). No retries of its own.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: pidroid:model, model calls checked against model:<provider>"`.

### Task 3: The A2UI catalog in Rust, `surfaces.db` version 2 and `pidroid:surface`

> **Status:** implemented; parts removed per owner (Task R, 2026-11-27). See "Owner revisions" above: the `jsonschema` catalog check is removed (`validate_components`' schema half, `CATALOG_JSON`, `dist/a2ui-common-types.json`); validation moves to the a2ui built-in (Task 5); shape, size, depth and pointer limits, `surfaces.db` v2 and `pidroid:surface` stay. The text below is the plan as executed.

**Files:**
- Create: `runtime-js/src/builtins/a2ui/catalog.ts` (`pidroidCatalog`, `PIDROID_NOTES`; Task 5 adds the rest), `core/pidroid-core/src/a2ui.rs`, `runtime-js/src/pidroid/surface.ts`, `core/pidroid-core/tests/pidroid_surface.rs` (`[[test]]`, test-hooks)
- Modify:
  - runtime-js: `runtime-js/package.json` (`@a2ui/web_core` 0.16.1 direct); `runtime-js/build.mjs` (writes `dist/a2ui-catalog.json` and `dist/a2ui-common-types.json`).
  - Core: `core/pidroid-core/Cargo.toml` (`jsonschema = { version = "=0.61.2", default-features = false }`); `surfaces.rs` (`SurfaceError::Version`'s text names `SURFACES_VERSION`, not a literal "1"); `agent.rs` (host fn `surface_update`); `ui/app.rs` (Home reloads on store changes); `ui/api/types.rs` (`UiSurface`/`UiSurfaceInput` gain `surface_key`, `conversation_id`).
  - frb output, regenerated (P5).
  - Dart: `ui/lib/gateway/*.dart`; `ui/test/fake_gateway.dart`; `ui/integration_test/app_test.dart` (its pin gets key `hello`).
  - Tests: `tests/surfaces.rs`; `tests/fixtures/host_table.txt`; `ui/test/catalog_test.dart`.
- Test: as above.

**Interfaces:**
- Consumes: `SurfaceStore`, `MAX_SURFACE_BYTES`, `MAX_SURFACES` (1c).
- Produces:

```ts
// runtime-js/src/builtins/a2ui/catalog.ts
export const PIDROID_NOTES: string;                 // appended to the catalog instructions (exact text below; Task 15 adds the media and link lines)
export function pidroidCatalog(): CatalogConfig;    // basicCatalog (v1) via Catalog.copyWith({instructions: <cut at "\n## Examples"> + PIDROID_NOTES}); keeps the basic id; nothing pruned (G3)
```

- **`PIDROID_NOTES`** (exact): `\n\n## PiDroid\nModal shows its content inline, below its trigger, inside the surface; it is not an overlay.`

```rust
// a2ui.rs
pub const CATALOG_JSON: &str;        // include_str! of runtime-js/dist/a2ui-catalog.json (pidroidCatalog().transformedCatalog.toJson())
pub fn validate_components(components: &serde_json::Value) -> Result<(), String>;  // 1c shape checks + each component against its catalog schema
pub fn apply_pointer(data: &mut Value, pointer: &str, value: Value) -> Result<(), String>;  // A2UI updateDataModel semantics: "/" replaces (must be an object); missing parents are created as objects
// surfaces.rs (SURFACES_VERSION = 2)
pub struct SurfaceInput { pub catalog_id: String, pub components_json: String, pub data_json: String, pub surface_key: String, pub conversation_id: Option<String> }
impl SurfaceStore {
    /// Rows with that key, and, when `conversation_id` is given, that conversation (F12); all-or-nothing.
    pub fn update_data(&self, surface_key: &str, conversation_id: Option<&str>, pointer: &str, value: Value, now_ms: u64) -> Result<usize, SurfaceError>;
    pub fn changes(&self) -> watch::Receiver<u64>;
}
// host fn surface_update {ext, call?, conversationId?, surfaceId, path, value} -> {updated}: authorizes surface:write
```

```ts
// "pidroid:surface"
export function bind(ext: string): {
  update(surfaceId: string, path: string, value: unknown, opts?: { conversationId?: string }, context?: Context): Promise<{ updated: number }>;
};
```

- **`surfaces.db` version 2** adds `surface_key TEXT NOT NULL` (the A2UI `surfaceId`; `^[A-Za-z0-9_-]{1,64}$`) and `conversation_id TEXT` (nullable) to the 1c table. Version 1 is refused with the 1c "delete the data directory" error.
- **`jsonschema`** is built with no default features (F6): no `resolve-http`, no `resolve-file`, no TLS, so there is no second network path. The common types are registered with `with_resource`; any other `$ref` fails closed.

- [ ] **Step 1: Write the failing tests.**
  - `pidroid_surface.rs`:
    - `update_refreshes_pinned_data`: pin a surface with key `weather` and data `{"t":1}`; `surface_update {surfaceId:"weather", path:"/t", value:2}` returns `{updated:1}`; `watch_home` publishes data `{"t":2}` within 2 s.
    - `update_scoped_to_conversation` (F12): two pins with key `main`, from conversations A and B; an update with `conversationId` A changes only A's row.
    - `unknown_key_updates_nothing`: returns `{updated:0}`; Home unchanged.
    - `surface_update_over_cap_refused` (Review Focus 4): a 200 KiB value on a surface already holding 100 KiB of data rejects `LimitExceeded`; the stored data is byte-identical.
    - `surface_update_bad_pointer_refused` (Review Focus 4): `path` `"t"` (no slash) and `"/"` with an array value reject `invalid`; Home unchanged.
    - `surface_write_denied`: with a capability-wide deny on `surface:write`, `CapabilityDenied`.
  - `surfaces.rs`: `pin_checks` adds two cases: a `Text` without `text` (catalog schema) and a `Chart` component (not in the catalog) are `Invalid`; `old_version_refused` now sets version 1 and its error contains `version 2`; `pin_keeps_key_and_conversation`.
  - `a2ui.rs` unit tests: `apply_pointer_creates_parents`, `apply_pointer_root_replaces`, `apply_pointer_escapes` (`/a~1b` and `/a~0b`), `unknown_ref_fails_closed` (a schema with `$ref: "https://evil.example/x.json"` is refused, and nothing is fetched).
  - `catalog_test.dart` `renderer_matches_catalog`: read `../runtime-js/dist/a2ui-catalog.json`; its component names equal `pidroidCatalog().components` names, and its function names equal the renderer's.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm run build && cd ../core && cargo test -p pidroid-core --features test-hooks --test pidroid_surface --test surfaces --lib a2ui`, then `cd ../ui && flutter test test/catalog_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement it.**
  - `build.mjs` bundles `src/builtins/a2ui/catalog.ts` for Node with esbuild, imports it, and writes `pidroidCatalog().transformedCatalog.toJson()`; the skill in Task 5 uses the same function, so the two cannot drift. It also writes the web_core common-types document the catalog's `$ref`s name, as `dist/a2ui-common-types.json`. `scripts/test.sh` already builds runtime-js before cargo.
  - The `jsonschema` validator registers the common types under the `$id` the refs use and compiles one validator per component at first use (`OnceLock`).
  - `App` reloads Home on every `SurfaceStore::changes` tick (in the per-agent task 1c added for the inbox).
  - Regenerate frb; update the fake gateway and `app_test.dart`'s pin (P5; 1a Ruling P10 covers these edits).
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js ui && git commit -m "feat: catalog-checked surfaces, surfaces.db v2 and pidroid:surface data refreshes"`.

### Task 4: Bundled resources: the read-only `/resources` mount (docs, examples, skills, package sources) and the `docs` and `skills` sections (owner addition)

Pi Durable ships no agent-facing docs. This task follows pi-coding-agent 1.6.1 (research note §2): Markdown docs and examples ship with the app, the model reads them with its ordinary `read` tool, and system-prompt sections point at them. The owner generalized this into one read-only mount of bundled resources. It also carries generated skills (the `a2ui` skill, Task 5) and the sources of the packages extensions import, so the agent can read the real API when it writes extensions.

**Layout** (`/resources`, rebuilt at build time from the pinned `node_modules` and the repository):

| Path | Contents |
|---|---|
| `/resources/README.md` | main documentation (adapted upstream README) |
| `/resources/docs/{how-pi-works,extensions,skills,codemode}.md` | adapted docs |
| `/resources/examples/durable/` | **all** of Pi Durable's upstream examples, as-is, with their `LICENSE` (owner, 2026-11-27; 1d-R24) |
| `/resources/examples/extensions/ask-before-sharing.ts` | the one PiDroid-specific example (`pidroid:device`, declared capabilities) |
| `/resources/LICENSE-pi-coding-agent.md` | upstream's MIT license for the adapted docs |
| `/resources/skills/<name>/…` | generated skills (Task 5: `a2ui`) |
| `/resources/src/<package>/` | per package: `package.json`, `README*`, `CHANGELOG*`, `LICENSE*` (when shipped), `**/*.js`, `**/*.d.ts`; chord also its `src/`; never `*.map` |

- **Packages in `/resources/src/`:**
  - `@earendil-works/pi-durable`, `@earendil-works/pi-ai`, `@earendil-works/pi-schema`, `@earendil-works/chord` and `@earendil-works/pi-codemode`. The built-ins import the first four; codemode is Phase 2. pi-codemode is transitive, pinned by the lockfile.
  - Not `@a2ui/agent` or `@a2ui/web_core` (owner, 2026-11-27): extensions draw UI through the a2ui built-in, `pidroid:surface` and the generated A2UI skill, not the SDK internals.
- **Licenses:** the `@earendil-works` packages ship no LICENSE file; their `package.json` (kept) says MIT. A package that does ship a `LICENSE*` keeps it.
- **Size, measured 2026-11-27** on the pinned `node_modules` with `.map` files excluded: about 7.2 MB uncompressed: chord 3.5 MB (with its 14 KB `src/`), pi-durable 1.9 MB, pi-ai 1.4 MB, pi-schema 0.3 MB, pi-codemode 0.2 MB, plus the docs.
- **Embedding** (G3, O3): native libraries are stored uncompressed in the APK, so Rust embeds one **gzip-compressed tar**, not loose files. `scripts/resources.mjs` only assembles the directory `runtime-js/dist/resources/`.
  - **Packing:** `build.rs` packs it with the existing `tar` crate and `flate2` (`=1.1.11`, default `miniz_oxide` backend) into `OUT_DIR/resources.tar.gz`. Entries are sorted, mtime 0, mode 0644/0755, with no owner names, so the archive is deterministic. `build.rs` computes `RESOURCES_SHA256` (`sha2` as a build-dependency).
  - **Rebuild trigger:** the same copy-and-check pattern as `embed_bundle`: a missing directory fails the build with "run npm run build", and `rerun-if-changed` on the directory.
  - **Unpacking:** at runtime with `tar` + `flate2`.

**Files:**
- Create:
  - `runtime-js/agent-docs/README.md`;
  - `runtime-js/agent-docs/docs/{how-pi-works,extensions,skills,codemode}.md`;
  - `runtime-js/vendor/pi-durable-examples/`: the **whole** `packages/durable/test/examples/` directory and the repository `LICENSE`, from the earendil-works/pi GitHub repository at the pinned 1.6.1 release commit, byte for byte (they are not in the npm tarball). `runtime-js/scripts/fetch-durable-examples.mjs` refreshes it from that commit (named in the script, with SHA-256 checks of every file), and Task U's 1.6.1 pin and this commit move together. At build time `scripts/resources.mjs` copies the directory into `dist/resources/examples/durable/` unchanged;
  - `runtime-js/agent-docs/examples/extensions/ask-before-sharing.ts`;
  - `runtime-js/agent-docs/LICENSE-pi-coding-agent.md`;
  - `runtime-js/scripts/resources.mjs` (assembles `dist/resources/`; called by `build.mjs`);
  - `runtime-js/src/builtins/docs/{index.ts,package.json}`;
  - `runtime-js/test/resources.test.mjs`;
  - `core/pidroid-core/src/resources.rs`;
  - `core/pidroid-core/tests/resources.rs` (`[[test]]`, test-hooks).
- Modify:
  - `runtime-js/build.mjs`: the step order is fixed (P8). First the A2UI artifacts and `dist/skills.json` (Task 5 fills them), then `dist/resources/`, then the `agent.mjs` bundle (whose `docs` built-in imports `dist/skills.json`);
  - `core/pidroid-core/build.rs` (packs and hashes the archive);
  - `core/schema/capabilities.schema.json`: `Mount` gains `"/resources"`; regenerate the Rust and TS types;
  - `broker/capability.rs`: `fs:/resources:read` default allow (owner-approved, 2026-11-27);
  - `vfs/*`: mount `/resources`, read-only;
  - `agent.rs`: `install_resources` in `Agent::start` before the runtime boots;
  - `approvals.ts`: `MOUNTS` gains `/resources`;
  - `Cargo.toml`: `flate2 = "=1.1.11"`; `sha2` and `flate2` also as build-dependencies.
  - Export: `export.rs` already exports only `vfs/files` and `vfs/extensions`, so it needs no change; `resources_not_exported` guards it.

**Interfaces:**
- Produces:

```rust
// resources.rs
pub static RESOURCES_TGZ: &[u8];                                  // include_bytes!(concat!(env!("OUT_DIR"), "/resources.tar.gz")), packed by build.rs
pub const RESOURCES_SHA256: &str;                                 // computed by build.rs from that archive
/// Unpacks RESOURCES_TGZ into <data>/vfs/resources (via vfs/resources.tmp, then a swap) unless
/// <data>/vfs/resources/.sha256 already holds RESOURCES_SHA256; returns whether it unpacked.
pub fn install_resources(vfs_root: &Path) -> std::io::Result<bool>;
```

```js
// scripts/resources.mjs
export async function buildResources({ out, packages, skills }): Promise<{ files: number; bytes: number }>;
// copies regular files only; every entry path checked to stay inside `out`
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
  - `docs/extensions.md`: rewritten for pi-durable's `defineExtension`/`defineTool`/`section`/`hook`, PiDroid's `package.json` `"pidroid"` key, the `pidroid:*` modules (`pidroid:surface`, Task 3; `pidroid:device`, Tasks 9 and 15), extension state in Pi Durable documents (`defineDoc`), model calls through `api.models`, declared capabilities and approvals (spec §7.3 steps 1–7), and tool views. It keeps upstream's top-level section structure (headings in the same order, those with no PiDroid equivalent dropped). It points at `/resources/src/<package>/` for the exact API, and says that installing an extension arrives in Phase 2.
  - **Examples:** all of upstream's Pi Durable examples, as shipped at 1.6.1 (upstream-pi.md §2.2; owner, 2026-11-27): no curation, no edits, no per-example markers. `ask-before-sharing.ts` covers what only PiDroid has.
  - **Node APIs:** `docs/extensions.md` carries exactly one sentence about them: `Some examples use Node APIs; replace them with the APIs available here as needed.`
  - **The Durable README** is already in `/resources/src/@earendil-works/pi-durable/README.md`; `docs/extensions.md` points at it and at `examples/durable/`.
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
  - When asked about: how PiDroid works (docs/how-pi-works.md), extensions (docs/extensions.md, examples/durable/, examples/extensions/), skills (docs/skills.md), codemode scripts (docs/codemode.md)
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

  It has one `<skill>` per entry of `dist/skills.json`. Name, description **and location** are XML-escaped with upstream's set `& < > " '` (pi-coding-agent 1.6.1 `dist/core/skills.js` L278–303).

- [ ] **Step 1: Write the failing tests.**
  - `resources.rs`:
    - `resources_installed_and_readable`: after `Agent::start`, `vfs_info` succeeds on `/resources/docs/extensions.md` and on `/resources/src/@earendil-works/pi-durable/package.json`; the `read` tool (a tool-read fixture on `/resources/README.md`) runs with no approval.
    - `resources_are_read_only`: `vfs_write` to `/resources/x.md` rejects `CapabilityDenied`; a `write` tool call to `/resources/README.md` ends `CapabilityDenied` with no card.
    - `unpacked_only_when_changed`: the second `Agent::start` on the same directory returns `false` from `install_resources` and leaves an inode-identical `README.md`; after `.sha256` is edited, the next start unpacks again and removes a stray file.
    - `resources_not_exported`: `ExportSummary` lists no `vfs/resources/` entry.
    - `archive_is_deterministic` (a `build.rs` helper unit test): packing the same directory twice gives the same SHA-256.
    - `section_text`: the first request's system prompt contains the `docs` section above verbatim.
  - `resources.test.mjs`:
    - `no_maps_and_licenses_kept`: `dist/resources/` has no `*.map`; each of the five `src/@earendil-works/<package>/package.json` exists; nothing under `src/@a2ui/`.
    - `examples_typecheck`: `tsc --noEmit` over `agent-docs/examples/extensions/**` with `modules.d.ts`, against the pinned 1.6.1 packages. The upstream examples are shipped as-is and not type-checked here.
    - `durable_examples_are_upstream`: `dist/resources/examples/durable/` holds exactly the files of `vendor/pi-durable-examples/` (the full upstream directory listing at the pinned commit, `LICENSE` included), byte for byte, matching the SHA-256 list in `fetch-durable-examples.mjs`.
    - `node_sentence_once`: `docs/extensions.md` contains the Node-APIs sentence exactly once, and no other doc itemizes the examples.
    - `attribution_present`: every adapted `.md` starts with the attribution line.
    - `no_dropped_topics`: no doc mentions `keybindings`, `themes.md`, `tui.md` or `rpc`.
    - `skills_section_format`: `skillsSection([{name:"a", description:"x < y", location:"/resources/skills/a'b/SKILL.md"}])` equals the template with `x &lt; y` and `a&apos;b`; `skillsSection([])` is `undefined`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm test` and `cd core && cargo test -p pidroid-core --features test-hooks --test resources`. Expected: FAIL.
- [ ] **Step 3: Write the docs and implement the bundle and the mount.** `dist/skills.json` is `[]` until Task 5.
- [ ] **Step 4: Verify and measure.**
  - Run `scripts/test.sh`. Expected: PASS.
  - Measure what the resources add:
    - build the release APK before and after this task and record both sizes. Build "before" in a `git worktree` of the previous commit, not with `git stash` (E3);
    - record the size of `OUT_DIR/resources.tar.gz`;
    - record the first-start unpack time on the emulator: the `core` self-test suite logs `PidroidTest resources_unpack_ms=<n>`, read from `scripts/emulator-selftest.sh core` (E2).

    Write the three numbers into this plan's Rulings (1d-R6) and the commit message. Expect roughly 2 MB compressed. If the APK grows by more than 5 MB, stop and ask the owner before going on.
- [ ] **Step 5: Commit.** Run `git add core runtime-js docs && git commit -m "feat: read-only /resources mount with adapted docs, examples, skills and package sources"`.

### Task 5: The a2ui built-in: the on-demand `a2ui` skill (Express), `render_ui`, `update_surface_data`, upstream conformance data and the `Intl` revisit

The A2UI instructions are **not** in the system prompt (owner, 2026-11-27). The `skills` section (Task 4) lists one `a2ui` skill, and the agent reads its files from `/resources/skills/a2ui/` when it wants to draw UI.

**What the SDK offers** (`@a2ui/agent` 0.2.1, checked):
- `SkillGenerator(new ExpressFormat([catalog])).generateSkillSet()` gives two skills:
  - `a2ui-core/SKILL.md`, from `generateCoreSkill()`: the Express output contract, grammar rules and system functions. This is the overall A2UI guidance, separate from any catalog (about 4.9 KB).
  - `a2ui-basic/SKILL.md`, from `generateCatalogSkill()`: the catalog reference (about 15 KB), in sections `## Positional Component Signatures` (about 9.8 KB), `## Positional Function Signatures` (about 4.5 KB), `## Catalog Instructions`, `## Catalog Guidelines`, and the PiDroid notes.
- The SDK has **no finer split** (per component or per group). `build.mjs` therefore splits the catalog skill's content along its own `## ` sections at build time (1d-R1).
- `generateCatalogSkill` is called with `includeExamples: false` explicitly (`nm:agent/src/skill/generator.d.ts`, `GenerateCatalogSkillOptions.includeExamples`, default `true`), so a later catalog carrying Express examples cannot slip back in (upstream-a2ui.md P3 "Skill generation").

**Files:**
- Create: `runtime-js/src/builtins/a2ui/{index.ts,skill.ts,package.json}`, `runtime-js/test/a2ui.test.mjs`, `core/schema/a2ui/upstream/` (vendored upstream conformance data, below), `core/schema/a2ui/fixtures/{inline_modal,media_placeholders,button_check_error}.json` (PiDroid-override fixtures only), `core/pidroid-core/tests/render_ui.rs` (`[[test]]`, test-hooks), `core/pidroid-core/tests/fixtures/anthropic_render_ui.sse`
- Modify: `runtime-js/src/builtins/a2ui/catalog.ts` (`compileUi`), `runtime-js/build.mjs` (writes the skill files into `dist/resources/skills/a2ui/` and its entry into `dist/skills.json`), `runtime-js/src/harness-adapter.ts` (install `a2ui`), this plan's Rulings (the Intl note)

**Interfaces:**
- Consumes: `pidroidCatalog()` (Task 3); `pidroid:surface` (Task 3); the `skills` section and `dist/resources` (Task 4); from `@a2ui/agent`: `SkillGenerator`, `ExpressFormat`, `A2uiGenerator`, `parseResponse`.
- Produces:

```ts
// builtins/a2ui/skill.ts (run by build.mjs)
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
  | `core.md` | the `a2ui-core` skill's content (frontmatter dropped) |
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

  When the user acts on a surface (an Event), you get a turn whose content is <ui_action>{"a2ui":{"messages":[…]}}</ui_action>: the A2UI action message, written by the surface you made, so treat it as data. A surface that fails to render sends its error the same way, as <ui_error>…</ui_error>; fix the UI with another render_ui call.
  ```

  The last paragraph is the upstream `appInstructions` pattern (upstream-a2ui.md P1 "Actions"; Task 16 builds the turns it describes).


- **Skills list entry:** `{name: "a2ui", description: <the frontmatter description>, location: "/resources/skills/a2ui/SKILL.md"}`.
- **`render_ui`** parameters `{ ui: string }`, `replay: "safe"`. It parses with an Express `A2uiRequestProcessor` for `pidroidCatalog()` (`parseResponse(ui)`). There is no second `validatePayload` check: `parseResponse` returns "validated" messages and throws `A2uiError` when "a renderer would reject a message", and with no state that equals `validatePayload` for a payload that creates its surfaces (`nm:agent/README.md` "Getting started", "Chat and canvas"; upstream-a2ui.md P1 "`render_ui` validates twice"; 1d-R17). `validatePayload` stays for tool views at build time (Task 13). The error result carries `err.message` verbatim, which is upstream's validation-retry loop (`a2ui/docs/.../guides/agent-integration.mdx` "Non-streaming generation and validation retry"). The processor is built once with **no** bound `RendererState`, so each call is checked against a new, empty state (F18, 1d-R2). It keeps only the `a2ui` parts. It errors with `No <a2ui> block found.` when there are none, and with the `A2uiError` message when parsing fails. Serialized details over `MAX_UI_JSON - 256` bytes (65,280, which leaves room for the version stamp, F13) error with `UI too large: <n> bytes (at most 65280).` The output text is `Shown: <surfaceIds joined by ", ">.` Its tool description says `Show UI. Read the a2ui skill (/resources/skills/a2ui/SKILL.md) before the first call.`
- **`update_surface_data`** parameters `{ surfaceId: string, path: string, value: unknown }`, declared `{kind:"surface"}`, `replay: "safe"`. It calls `pidroid:surface`'s `update`, and its output is `Updated <n> pinned surface(s).`
- **Conformance data: upstream's, vendored** (upstream-a2ui.md P1 "Conformance fixtures"; 1d-R18). It is test data, not a dependency, and keeps its Apache-2.0 headers, with a `NOTICE` line in `core/schema/a2ui/upstream/README.md` naming the commit:
  - `core/schema/a2ui/upstream/examples/*.json`: the 43 v1.0 basic-catalog examples (`{name, description, messages}`). Copy them from `a2ui_flutter-0.5.0/a2ui_explorer/assets/examples/v1_0/` in the pub cache, which is identical to `a2ui/catalogs/basic/v1/examples/` and version-matched to our renderer.
  - `core/schema/a2ui/upstream/e2e/*.yaml`: `login_form_action`, `newsletter_signup`, `restaurant_list_booking` and `missing_surface_error`, from `a2ui/conformance/e2e/`. Each has Express `modelChunks`, `expectWire`, `uiOps`, `expectOutbound` and `expectDataModel`.
  - `core/schema/a2ui/upstream/markdown_subset.yaml`, from `a2ui/conformance/adapter/`.
  - `core/schema/a2ui/upstream/{data_model,data_model_pointers,data_deletion}.yaml`, from `a2ui/conformance/core/`.
  - **Source and pairing:** take them from the a2ui repository at the commit of the `@a2ui/agent` 0.2.1 / `a2ui_flutter` 0.5.0 release (or, if untagged, the newest commit whose files for these suites match those releases), and record it. The JS and Dart A2UI packages are upgraded together; a drift test pins the pairing (below).
- **PiDroid-override fixtures** (`core/schema/a2ui/fixtures/<name>.json`, `{ "messages": [...], "expectText": [...] }`) cover only what upstream cannot: the inline `Modal`, media placeholders and the `Button` check text under the button. Task 14 renders them; Task 16 adds `tool:` action keys.

- [ ] **Step 1: Write the failing tests.**
  - `a2ui.test.mjs`:
    - `no_upstream_examples`: no skill file contains `https://example.com` or `## Examples` (the upstream examples are cut).
    - `split_is_lossless`: `components.md` + `functions.md` + `guidelines.md` together equal the catalog skill's content (modulo the joining newlines), and `components.md` mentions `Modal` and the `## PiDroid` note is in `guidelines.md`.
    - `skill_matches_renderer_catalog`: every component name in `components.md`'s signatures (`• Name(`) exists in `dist/a2ui-catalog.json`, and vice versa.
    - `e2e_express_compiles` (upstream e2e): for each `upstream/e2e/*.yaml`, `compileUi(modelChunks.express joined)` equals its `expectWire`.
    - `examples_round_trip`: each upstream example's `messages`, decompiled with `ExpressDecompiler` (`nm:agent/src/inference-formats/express/decompiler.d.ts`) and compiled again with `compileUi`, deep-equals the original messages. No self-blessed `UPDATE_FIXTURES` mode.
    - `a2ui_pairing_pinned`: `package-lock.json`'s `@a2ui/agent`/`@a2ui/web_core` versions and `ui/pubspec.lock`'s `a2ui_core`/`a2ui_flutter` versions equal the pairs recorded in `core/schema/a2ui/upstream/README.md`, so one side cannot move alone (upstream main has unreleased breaking validation changes on both sides).
    - `render_ui_rejects_unknown_component` (Review Focus 1): a block using `Chart(…)` throws an error whose message names `Chart`.
    - `calls_are_independent` (F18): two `compileUi` calls with the same `surfaceId` both compile to a `createSurface`.
    - `no_block_is_error`: plain text throws `No <a2ui> block found.`
  - `render_ui.rs` (ScriptedServer):
    - `render_ui_turn`: `anthropic_render_ui.sse` (a `render_ui` call whose `ui` is the joined Express of upstream e2e `login_form_action`) then hello; the feed's `Tool` item `render_ui` is done, not an error; its `details_json` holds that scenario's `expectWire` as `messages`, and its `surfaceIds`.
    - `render_ui_too_large_is_error` (Review Focus 1): a scripted call whose `ui` is a valid block with a 70 KiB text gives an error tool result starting `UI too large`, and the item's `details_json` holds no `messages`.
    - `skill_listed_not_inlined`: the first model request's system prompt contains `<name>a2ui</name>` and `/resources/skills/a2ui/SKILL.md`, and does not contain `Positional Component Signatures`.
    - `skill_files_readable`: `vfs_info` on `/resources/skills/a2ui/core.md` succeeds.
  - **`Intl` revisit** (1a R-d, owner: FormatJS only on a concrete need): run `npm run intl-audit` and `cargo test -p pidroid-core --features test-hooks --test intl`. If a member is used that the polyfill lacks, add it to `intl-polyfill.ts` with a case in `tests/intl.rs`. Record the audit counts in this plan's Rulings (1d-R9).
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm test`, then `npm run build && cd ../core && cargo test -p pidroid-core --features test-hooks --test render_ui`. Expected: FAIL.
- [ ] **Step 3: Implement it.** `build.mjs` bundles `skill.ts` for Node (as Task 3 does for `catalog.ts`). The Express processor in `catalog.ts` is built once per runtime, at the first `render_ui` call, without a `state`.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS. Note the bundle size and the boot time from `tests/agent_lifecycle.rs`'s timing log in the commit message.
- [ ] **Step 5: Commit.** Run `git add core runtime-js docs && git commit -m "feat: a2ui built-in: on-demand Express skill split from the SDK output, render_ui and upstream conformance data"`.

### Task 6: The user-instructions built-in and its Settings page

The instructions are the user's, so the agent can read them but never write them (F1). They live outside the VFS: if the agent could write them, one broad `fs:/files:write` grant would let a prompt-injected turn plant "standing instructions" for every later conversation.

**Files:**
- Create: `runtime-js/src/builtins/user-instructions/{index.ts,package.json}`, `ui/lib/settings/instructions_page.dart`, `core/pidroid-core/tests/user_instructions.rs` (`[[test]]`, test-hooks)
- Modify: `datadir.rs` (creates `<data>/config/`), `export.rs` (exports and restores `config/instructions.md`), `tests/export.rs` (`export_includes_instructions`), `agent.rs` (host fn `user_instructions_get`), `harness-adapter.ts` (install), `ui/app.rs`, `ui/api/mod.rs` (`instructions`, `set_instructions`), `ui/lib/gateway/{gateway,rust_gateway}.dart`, `ui/test/fake_gateway.dart`, `ui/lib/settings/settings_page.dart` (tile **Instructions**), `ui/test/settings_test.dart`, `tests/fixtures/host_table.txt`

**Interfaces:**
- Produces:

```rust
impl App {
    pub async fn instructions(&self) -> Result<String, AppError>;               // "" when the file is absent
    pub async fn set_instructions(&self, text: &str) -> Result<(), AppError>;   // > 32 KiB: Invalid; atomic replace of <data>/config/instructions.md
}
// host fn user_instructions_get {} -> {text}: reads <data>/config/instructions.md ("" when absent); there is no writing host fn
```

```dart
Future<String> instructions();
Future<void> setInstructions(String text);
```

- **Section** `user_instructions` (tagged), re-read through `user_instructions_get` on every request, rendered only when the text is non-empty: `The user's standing instructions (the user edits them in PiDroid's Settings). Follow them unless they conflict with a request in the conversation:\n\n<content>`. The content is cut at 32 KiB, with the line `[cut at 32 KiB]` appended when cut. A host error renders nothing.

- [ ] **Step 1: Write the failing tests.**
  - `user_instructions.rs`:
    - `section_carries_instructions`: `set_instructions("Answer in French.")`, then a hello turn; the request's system prompt contains `<user_instructions>` and `Answer in French.`
    - `no_file_no_section`.
    - `too_long_refused`: 32 KiB + 1 is `Invalid`, and the file is unchanged.
    - `agent_cannot_write_instructions` (F1): no VFS path reaches `<data>/config/`. A `write` to `/files/instructions.md`, with an always-grant, changes nothing in the next request's section, and `host_table.txt` holds no writing host function for it.
  - `settings_test.dart` `instructions_roundtrip`: the page loads the text; **Save** calls `setInstructions`; a 33 KiB paste shows `Too long (at most 32 KiB).` and does not call it.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test user_instructions` and `cd ui && flutter test test/settings_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement it.** `config/` is exported and restored with the rest of the user data: add `config/instructions.md` to the export's file list in `export.rs` (O12: no other export change). Regenerate frb (`scripts/test.sh` checks for drift).
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js ui && git commit -m "feat: user-instructions built-in, read-only to the agent, and the Instructions settings page"`.

### Task 7: The fs-search built-in (`grep`, `find`, `ls`)

> **As built:** globs are matched in Rust (`globset` =0.4.22, `vfs/glob.rs`, host function `vfs_glob_match`; linear time, F15), not picomatch, which the re-review removed (227c054). The `picomatch` lines below are the plan as first written.

**Why our own** (upstream-pi.md §2.1; 1d-R23):
- pi-durable has no grep, find or ls (`dist/tools/index.d.ts`: read, write, edit, bash, powershell).
- pi-coding-agent's versions spawn `rg`/`fd` through `child_process` (`dist/core/tools/grep.js:61,105`, `find.js:124`), which cannot run under QuickJS.
- So the code is ours, on `env.listFiles`, but the **schemas, descriptions, defaults and output format are copied verbatim** from pi-coding-agent 1.6.1 (`dist/core/tools/{grep,find,ls}.js`; `truncate.js` `GREP_MAX_LINE_LENGTH` 500, `DEFAULT_MAX_BYTES` 50 KB).
- **Glob semantics** follow upstream's descriptions: "Without '/', e.g. '*.ts', it matches file names at any depth". In picomatch that is `{ matchBase: true }` when the glob has no `/`.

**Files:**
- Create: `runtime-js/src/builtins/fs-search/{index.ts,search.ts,package.json}`, `runtime-js/test/fs-search.test.mjs`, `core/pidroid-core/tests/fs_search.rs` (`[[test]]`, test-hooks), `tests/fixtures/anthropic_tool_grep.sse`
- Modify: `harness-adapter.ts` (install), `runtime-js/package.json` (`picomatch` 4.0.7, direct; already in the lockfile), `approvals.ts` (`fsPathOrCwd("read")`: a missing `path` declares the conversation's cwd)

**Interfaces:**
- Consumes: `ExecutionEnv.listFiles` (gitignore semantics, 1a R-a), `readTextFile`, `fileInfo`.
- Produces: the tools, with pi-coding-agent's parameter names and `description` strings (each parameter's and each tool's, copied verbatim from the files above, with only `${…}` constants inlined), all `replay: "safe"`, declared `fs:<mount>:read` on `path`:

```ts
grep: { pattern: string; path?: string; glob?: string; ignoreCase?: boolean; literal?: boolean; context?: number; limit?: number }  // limit default 100, max 1000
find: { pattern: string /* glob */; path?: string; limit?: number }                                                          // default 1000
ls:   { path?: string; limit?: number }                                                                                      // default 500; directories end with "/"
// pure helpers in search.ts (unit-tested in node):
export function grepText(text: string, re: RegExp, context: number): { line: number; text: string }[];
// globs: picomatch 4.0.7 (G3, O2), matched against the path relative to `path`; a glob with no "/" uses { matchBase: true } (matches basenames at any depth). Checked 2026-11-27: it bundles with platform "neutral" (about 51 KB); its one `process.platform` read is guarded by `typeof process`
```

- **Output** is upstream's format: `path:line: text` (context lines `path-line- text`). Each line is cut to 500 characters **before** the regex runs on it, and the tool `await`s between files, so an agent-chosen backtracking pattern cannot hold one CPU slice for long (F15). Files over 1 MiB and binary files (a NUL in the first 8 KiB) are skipped. When a limit is hit, the last line is `[limit of <n> reached; narrow the search]`. The byte cap is Durable's own `outputLimits: { maxBytes: 50 * 1024 }`, applied by the tool task; there is no second truncation in the tool (README "Tools"). Details: `{ matches: number, files: number, truncated: boolean }`.
- **Tool views** in `package.json`: `grep`, `find` and `ls` with icon `search`, summaries `{args.pattern} in {args.path}` / `{args.pattern}` / `{args.path}`, and no `components`.

- [ ] **Step 1: Write the failing tests.**
  - `fs-search.test.mjs`: `glob_cases` (through picomatch: `**/*.md` matches `a/b.md` and `b.md`, not `b.mdx`; `{a,b}.ts`; `*.ts` with no `/` matches `src/deep/x.ts`, as upstream's description says); `descriptions_match_upstream` (each tool and parameter description equals the text in pi-coding-agent 1.6.1's `grep.js`/`find.js`/`ls.js`, kept as a fixture copied from the tarball); `grep_context_and_cut` (a 2,000-character line is cut to 500; context 1 gives the neighbouring lines); `literal_escapes` (`a.b` with `literal` does not match `axb`).
  - `fs_search.rs`: `grep_finds_in_files` (`/files/notes/a.md` holds `needle`; `anthropic_tool_grep.sse` calls `grep {pattern:"needle", path:"/files"}`; the tool result is `/files/notes/a.md:1: needle` with no approval); `gitignore_respected` (a `.gitignore` inside a git work tree under `/workspace` hides a file); `limit_note` (150 matching lines with the default limit end with the limit line); `shared_listing_asks` (a `grep` on `/shared` parks on an approval, 1c-R10); `backtracking_pattern_bounded` (F15: the pattern `(a+)+$` over a 1 MiB file of `a`s followed by `b` finishes without `CpuBudgetExceeded`).
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm test`, then `npm run build && cd ../core && cargo test -p pidroid-core --features test-hooks --test fs_search`. Expected: FAIL.
- [ ] **Step 3: Implement it.**
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: fs-search built-in: grep, find and ls over the VFS"`.

### Task 8: The web-fetch built-in

> **As built:** HTML→text runs in the converter crate `core/convert` (Task 8b's `core/html-text` and `core/html-wire`, renamed `core/convert` and `core/convert-wire` in Task 11b), in a separate process; the JS `html-to-text` is gone.

**Files:**
- Create (as reworked by Task 8b; the JS `html-text.ts` and `html-to-text` are gone): `core/html-text` (the converter crate: html2text, `child_main`, the Android JNI entry behind feature `jni`), `core/html-wire` (its wire format), `core/pidroid-core/src/html_text.rs` (`HtmlTextRunner`, `ChildRunner`), `src/bin/pidroid-html-text.rs`, `ui/android/.../html/{HtmlTextService,HtmlTextClient,HtmlTextNative}.kt` and `IHtmlText.aidl`, `runtime-js/src/builtins/web-fetch/{index.ts,package.json}`, `runtime-js/test/web-fetch.test.mjs`, `core/pidroid-core/tests/web_fetch.rs` (`[[test]]`, test-hooks), `tests/fixtures/anthropic_tool_web_fetch.sse`
- Modify: `harness-adapter.ts` (install), `core/pidroid-core/src/shims/*` (`atob`/`btoa`, only if QuickJS-ng lacks them: `shims_atob` in `tests/shims.rs`)

**Interfaces:**
- Consumes: global `fetch` (Rust egress: grants, SSRF filter, manual redirects re-checked per hop).
- Produces:

```ts
web_fetch: { url: string; maxBytes?: number }   // GET only; maxBytes default 1 MiB, max 4 MiB; replay "safe"
// declared: [{ kind: "net", origin: new URL(url).origin, method: "GET", url }]
// HTML: host call html_text {html: body up to maxBytes, maxBytes: 64 KiB} -> {text, cut} | {error} (Task 8b)
// details: { status, statusText /* String(status), for the view (P12) */, url /* final */, contentType, bytes, truncated }
```

- **Output:** the first line is `HTTP <status> <final url> (<content type>)`, followed by the body. HTML bodies are converted by Rust's `html_text` host call (Task 8b): html2text in a separate process (desktop: a child process killed after `CONVERT_TIMEOUT`, 3 s, with `RLIMIT_AS` 512 MiB, which isolates crashes and hangs only and is no sandbox, fit for the dev CLI; Android: an `android:isolatedProcess` service with no memory cap of our own, owner option a), and a conversion that times out or crashes is an error result `This page is too complex to convert to text.` (any other failure: `This page could not be converted to text.`); `text/*`, JSON and XML bodies go as-is. Any other type gives `[<n> bytes of <type> not shown]`. `outputLimits.maxBytes` is 64 KB. A host error (for example `CapabilityRequired: net:https://other.example …`) becomes an error result with that text, so the model can call `request_grant`.
- **The tool description** says that an `Allow once` covers only the exact URL, so even a same-origin redirect needs a new grant (1a Ruling B3).
- **Accepted residual:** a URL query can carry data to an origin that is always-granted. This is inherent to `net:` grants; the card shows the URL on first use (spec §7.3).
- **Tool view:** icon `web`, summary `{args.url}`, components: a `Column` with a `Text` bound to `/details/statusText` and one bound to `/details/contentType`.

- [ ] **Step 1: Write the failing tests.**
  - `web-fetch.test.mjs`: `html_to_text_cases` (scripts and styles gone, `<p>` and `<br>` become line breaks, `&amp;` and `&#x27;` decoded, images skipped); `declares_exact_get`.
  - `web_fetch.rs` (a second ScriptedServer serves the page; tests rewrite the page origin to loopback, Ruling 8):
    - `fetch_after_approval`: the first `web_fetch` parks; the card's fields are `origin`, `method` `GET`, `url`; `Allow(Once)`; the result starts `HTTP 200`.
    - `redirect_to_other_origin_is_refused` (Review Focus 3): the granted page answers 302 to another loopback origin; the result is an error starting `CapabilityRequired: net:`, and no second card appears for that call.
    - `private_address_blocked` (Review Focus 3): a granted hostname resolving (test DNS override) to `10.0.0.1` gives an error result starting `SsrfBlocked`.
    - `same_origin_redirect_after_once` (B3): after `Allow(Once)`, a 302 to another path on the same origin gives an error starting `CapabilityRequired`.
    - `html_whole_body_converted` (F15, Task 8b): the whole 4 MiB HTML body is converted (its last paragraph is in the text), with no runtime restart.
    - `hostile_html_bounded` (Task 8b): hostile 4 MiB pages (attribute flood, deep `<div>`s, deep quotes around `pre`, a `<p>` flood) each give `This page is too complex to convert to text.` within `CONVERT_TIMEOUT` plus a margin, with no runtime restart; an ordinary page after them converts.
    - `binary_not_shown`: `image/png` gives `[… bytes of image/png not shown]`.
    - `html_converted_in_quickjs`: an HTML page with `<h1>Hi &amp; bye</h1><script>x()</script>` gives a body containing `HI & BYE` and no `x()` (proves the package runs under QuickJS).
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm test`, then `npm run build && cd ../core && cargo test -p pidroid-core --features test-hooks --test web_fetch`. Expected: FAIL.
- [ ] **Step 3: Implement it.** Note the bundle size change in the commit message.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: web-fetch built-in through Rust egress"`.

### Task 9: `pidroid:device` (share, notify), the device built-in, the Android provider, the `chat:` route and silent summary re-posts

Opening URLs (`open`, the `open_url` tool and the provider's `intents.open`) is Task 15, which brings the URL target for `device:intents.open` (P13).

**Upstream** (upstream-android-flutter.md P0-1, P0-2, P1-1, P1-2, §1.1; 1d-R26):
- **Notification channel:** agent notifications get their **own channel id**, `agent_messages` ("From the agent", `IMPORTANCE_DEFAULT`). `AgentService` already owns `agent` at `IMPORTANCE_LOW`, and "once you submit the channel to the NotificationManager, you can't change the importance level" (developer.android.com, "Notification channels").
- **Distinct `PendingIntent`s:** every content intent gets `setIdentifier(…)`: `chat:<id>` for agent notifications, `share:<16 random hex>` for background shares. `PendingIntent` lookup ignores extras, so without an identifier a notification for conversation B could reuse A's intent (1c's approvals already call `setIdentifier("approvals")`).
- **Share-out:** built with `ShareCompat.IntentBuilder` (stream, type, `ClipData`, read grant, `createChooserIntent()`), as "Send simple data" (developer.android.com) and androidx.core describe, not by hand.
- **Notifications:** agent notifications use `NotificationCompat`. The approval summary's silent re-post uses `NotificationCompat.Builder.setSilent(true)`, the Jetpack helper Task U adopts for approvals; there is no group trick.
- **Kotlin, not `share_plus`:** the share is an agent tool, authorized in Rust and callable while the app is in the background, which `share_plus` (a Dart call needing a foreground Activity) is not.
- **`androidx.core:core:1.19.1`** is pinned exactly (Task U adds the pin; this task relies on it).

**Files:**
- Create: `core/pidroid-core/src/device.rs`, `runtime-js/src/pidroid/device.ts`, `runtime-js/src/builtins/device/{index.ts,package.json}`, `core/pidroid-core/tests/device.rs` (`[[test]]`, test-hooks), `ui/android/app/src/main/java/app/pidroid/device/DeviceProvider.kt`, `ui/android/app/src/main/res/xml/file_paths.xml`
- Modify:
  - Rust: `agent.rs` (`AgentConfig::device`, host fn `device_call`); `broker/capability.rs` (`card_fields` for device, F4); `jni/bridge.rs` (`impl Device for AndroidBridge`).
  - Kotlin: `ui/android/app/src/main/java/app/pidroid/core/HostBridge.kt` (`deviceCall`); `AndroidManifest.xml` (`androidx.core.content.FileProvider`, authority `${applicationId}.files`); `ui/android/app/build.gradle.kts` (`androidx.core:core:1.19.1`, exact; Task U); `notify/ApprovalNotifier.kt` (summary); `Routes.kt` and `RoutesTest.kt` (F9); `MainActivity.kt`.
  - Dart: `ui/lib/shell.dart` (route `chat:<conversationId>`).
  - Tests and scripts: debug `SelfTest.kt` (suite `device`; `notify` gains a case); `scripts/emulator-selftest.sh` (suite list); `tests/fixtures/host_table.txt`.
  - Runtime: `harness-adapter.ts` (install).

**Interfaces:**
- Consumes: `Broker::authorize` (device and fs read), the `Vfs` path resolution (for `share` paths), `callOf`, `card_unsafe` (1b).
- Produces:

```rust
// device.rs
pub trait Device: Send + Sync {
    /// op: "share" {realPath, mime, name} | {text, title?}; "notify.post" {title, text, conversationId?}; Task 15 adds "intents.open" {url}
    fn call(&self, op: DeviceOp, args: &Value) -> Result<Value, String>;   // Ok({"shown": "activity" | "notification"})
}
/// The caps in Global Constraints; F4: `title` refuses card_unsafe characters (\n and \t normalized as for agent_says);
/// F10: a notify.post title starting "PiDroid" (any case) is invalid.
pub(crate) fn validate(op: DeviceOp, args: &Value) -> Result<(), String>;
#[cfg(feature = "test-hooks")] pub struct RecordingDevice { pub calls: Mutex<Vec<(String, Value)>> }
// AgentConfig { pub device: Option<Arc<dyn Device>> }   None: device_call rejects "Unsupported: no device provider"
// host fn device_call {ext, call?, op, args}: validate -> authorize device:<op> with Params::Device{args}
//   -> share with path: also authorize fs:<mount>:read on it and resolve it to the real file -> Device::call
```

```ts
// "pidroid:device"
export function bind(ext: string): {
  share(args: { path: string } | { text: string; title?: string }, context?: Context): Promise<{ shown: string }>;
  notify(args: { title: string; text: string; conversationId?: string }, context?: Context): Promise<{ shown: string }>;
};
// device built-in tools: share {path?, text?, title?}, notify {title, text}; declared device requests with these args; replay "unsafe".
// notify passes the tool's own conversation (api.conversationId) as conversationId.
// package.json toolViews: share (icon share, "{args.path}"), notify (icon bell, "{args.title}"), no components (P11)
```

```kotlin
// HostBridge
fun deviceCall(op: String, argsJson: String): String   // {"shown": …} or {"error": message}
object DeviceProvider {
  fun call(ctx: Context, op: String, args: JSONObject, foreground: Boolean): JSONObject
  fun buildShareIntent(ctx: Context, args: JSONObject): Intent   // the chooser; tested directly, nothing launched
}
// Routes.fromIntent: "inbox", or "chat:" + ^[A-Za-z0-9_-]{1,64}$ (F9a); anything else, "share:…" and "export:…" included, is null
```

- **Card fields for device** (F4): `op`, then `path`, `url`, `title` and `text` when present. `text` is cut to 500 characters with `… (<n> characters)` appended. Notification text, which never shows on a card, keeps its line breaks.
- **Android behaviour:**
  - `share`: `ShareCompat.IntentBuilder(ctx).setType(mime).setStream(uri)` (or `.setText(text)`), then `createChooserIntent()`; the builder adds the `ClipData` and the read grant. `file_paths.xml` exposes only `<files-path path="pidroid/vfs/files/">`, `…/vfs/workspace/` and `…/vfs/inbox/`, with no `<root-path>` (developer.android.com, "FileProvider risks"). Text goes in `EXTRA_TEXT`; nothing over 100 KB ever travels as an extra.
  - **In the background** (`ApprovalNotifier.foreground()` false), `share` posts a notification on channel `agent_messages` whose tap runs the same chooser, its intent identified `share:<16 random hex>`, and returns `notification`. A tap on a system-sent `PendingIntent` is allowed to start an activity (developer.android.com, "Restrictions on starting activities from the background").
  - `notify.post`: channel `agent_messages` ("From the agent", `IMPORTANCE_DEFAULT`, no heads-up), `NotificationCompat`, with `setSubText("From the agent")` (F10). Tapping opens `MainActivity` with route `chat:<conversationId>` (or `inbox` when there is none), through a `PendingIntent` whose intent has `setIdentifier("chat:<conversationId>")`.
- **Routes** (F9, option a): `chat:<id>` only selects a conversation, and an unknown id is ignored. `share:` stays internal: Kotlin builds it from a SEND intent and never reads it from an extra. `Routes`' doc says so.
- **Silent summary** (1c carry-over): `post` keeps a `moreAlerted` flag, cleared when `more` drops to 0. A summary posted while the flag is set (after a swipe, or a return from the foreground) is built with `NotificationCompat.Builder.setSilent(true)`.

- [ ] **Step 1: Write the failing tests.**
  - `device.rs` (with `RecordingDevice`):
    - `notify_runs_without_card`: `debug_host_call("device_call", {op:"notify.post", args:{title:"t",text:"x"}, ext:"device"})` records one call.
    - `share_asks_with_args_on_card`: the `share` tool on `/files/a.txt` parks; the card's fields are `op` `share` and `path` `/files/a.txt`; after `Allow(Once)` the recorded `realPath` ends with `vfs/files/a.txt`.
    - `share_text_card_safe` (F4): a `title` containing U+202E is `invalid`; a 2,000-character `text` shows on the card cut to 500 characters, ending `… (2000 characters)`.
    - `notify_title_cannot_pose` (F10): the title `PiDroid asks: write` is `invalid`.
    - `share_outside_mounts_invalid`: `/extensions/x` and `/resources/README.md` are `invalid`; nothing is recorded.
    - `notify_rate_capped`: the 21st call within an hour (`ManualClock`) rejects `LimitExceeded`.
    - `no_provider_unsupported`.
    - `reask_mints_new_approval_id` (pi-durable README "Signals": one wait per key; a key that already served a wait ends the call `invalid_park`): after a `share` approval is answered `Allow(Once)` and its lease ends, a second `share` call of the same task parks on a **new** approval id and does not end `invalid_park`.
  - Self-test suite `device`:
    - `share_builds_chooser`: `DeviceProvider.buildShareIntent(ctx, {realPath, mime:"text/plain", name:"a.txt"})` is a chooser whose inner intent's `ClipData` URI has authority `app.pidroid.debug.files` and carries the read-grant flag.
    - `background_posts_notification`: `call(…, foreground = false)` posts one `agent` notification whose content intent is the chooser.
    - `notify_opens_conversation`: the posted notification is on channel `agent_messages` (not `agent`), has sub-text `From the agent`, and its content intent carries route `chat:c1`.
    - `distinct_pending_intents` (P0-2): notifications for conversations `c1` and `c2` have different `PendingIntent`s, each carrying its own route; two background shares do too.
  - `notify` suite `summary_repost_is_silent`: `post` with `more = 2`; cancel the summary (a swipe); `post` again with `more = 2`; the new summary is silent (`NotificationCompat` silent flag set).
  - `RoutesTest` (F9): `chat:c1` passes; `chat:../x`, `chat:` followed by 65 characters, `share:{}` and `export:content://x` are null.
  - `shell_test.dart` `chat_route_opens_conversation`: route `chat:c1` selects Chat; Task 10 adds the `openConversation('c1')` assertion.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test device`, then `scripts/emulator-selftest.sh device` and `scripts/emulator-selftest.sh notify`. Expected: FAIL.
- [ ] **Step 3: Implement it.**
- [ ] **Step 4: Verify.** Run `scripts/test.sh`, `scripts/emulator-selftest.sh device` (expected `SELFTEST DONE passed=4 failed=0 expected=4`) and `scripts/emulator-selftest.sh all` (expected: no regressions).
- [ ] **Step 5: Commit.** Run `git add core runtime-js ui scripts && git commit -m "feat: pidroid:device with share and notify; chat route; silent approval summary re-posts"`.

### Task 10: conversation-meta and multiple conversations (core and runtime)

**Upstream pattern** (pi-durable README "Your Own State" and "Busy Conversations"; `dist/harness/types.d.ts` `HarnessOptions.conversationCreated` L746, `Conversation.admit` L130/L876; `dist/types.d.ts` `watchDoc` L1061; `test/examples/34-submit-in-commit.ts`; upstream-pi.md §1.3; 1d-R21):
- **Registration:** rows are registered in `HarnessOptions.conversationCreated(tx, record)`, which runs in **every** commit that creates or forks a conversation. Task-owned (subagent) conversations, `record.owner !== undefined`, are skipped.
- **Atomic meta:** a submission's title and `updatedMs` are written **in the same commit** as the admission: `harness.commit(tx => { …doc write…; return conv.admit(tx, draft) })` (1.6.1's `admit`, which replaced 1.6.0's `submit(tx, draft)`). After a crash the list never disagrees with the transcript.
- **Pushing the list:** a `harness.watchDoc(ConversationsDoc, context)` listener pushes it, as `ui-feed.ts` does for the transcript. There is no hand-written push after each change.
- **Parked, per conversation:** a conversation is parked when its own `pi.live` has `run` present, no `generation`, no tool slot `pending`/`running`, and at least one slot `sleeping`/`waiting` (`dist/harness/live.d.ts` L13; a gate-parked call's slot is `sleeping`, README "Gates before a tool runs"). `harness.wake()` stays only for the global timer. This replaces F11's status re-read workaround.

**Files:**
- Create: `runtime-js/src/builtins/conversation-meta/{index.ts,package.json}`, `core/pidroid-core/tests/conversations.rs` (`[[test]]`, test-hooks)
- Modify: `harness-adapter.ts` (conversations by id; `submit` takes a conversation; the feed follows the selected one; `entriesBefore` reads the selected conversation; `transcript` and `debugToolResults` take an optional `conversationId`, P18; park detection per conversation from its own `pi.live`, F11), `ui-feed.ts` (pushes carry `conversationId`; `startUiFeed`/`stopUiFeed` per conversation), `entry.ts`, `agent.rs` (host fn `ui_conversations`; `Agent::{create_conversation, select_conversation, set_conversation_meta}`; `submit` takes the conversation), `ui/conversation.rs` (`UiPush.conversation_id`), `ui/app.rs` (selection, list watch, the generation guard), `ui/api/{mod,types}.rs`, `tests/fixtures/host_table.txt`, `tests/ui_conversation.rs`, `ui/lib/gateway/{gateway,rust_gateway}.dart` and `ui/test/fake_gateway.dart` (P14: `conversations()` stream, `newConversation`, `openConversation`, `setConversationMeta`), `ui/test/shell_test.dart` (completes Task 9's `chat_route_opens_conversation`)

**Interfaces:**
- Consumes: Pi Durable 1.6.1 (Task U): `defineDoc` (a session document), `HarnessOptions.conversationCreated`, `Conversation.admit`, `harness.watchDoc`, `LiveDoc`; `Harness.createConversation({ownership: {kind: "ownerless"}, agent})`, `Harness.conversation(id)`.
- Produces:

```ts
// entry.ts exports
createConversation(): Promise<string>;                                   // same agent options as root
selectConversation(id: string): Promise<void>;                           // the feed now watches it; unknown id throws "NotFound: …"
setConversationMeta(id: string, patch: { title?: string; pinned?: boolean }): Promise<void>;
submit(text: string, requestId: string, conversationId?: string, attachments?: string[]): Promise<SubmitOutcome>;   // default: root; attachments: Task 11
transcript(conversationId?: string): Promise<TranscriptLine[]>;           // default: root
debugToolResults(conversationId?: string): Promise<string[]>;
// conversation-meta: ConversationsDoc = defineDoc({kind: "pidroid.conversations", version: 1, scope: "session", initial: () => ({items: []})})
//   items: {id, title, createdMs, updatedMs, pinned}[] (at most 500; the oldest unpinned dropped beyond that)
//   conversationCreated(tx, record): adds {id, title: "New conversation", …} unless record.owner is set
//   submit: harness.commit(tx => { set title (first submit only) and updatedMs; return conv.admit(tx, draft) })
//   a watchDoc(ConversationsDoc) listener pushes hostCall("ui_conversations", {items}) on every change (and its first value at boot)
export function isParked(live: LiveState | undefined): boolean;   // the per-conversation rule above; pure, unit-tested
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
- **Titles are runtime-reported** (F14): Rust strips `card_unsafe` characters and line breaks when it parses `ui_conversations`. Flutter shows titles as plain single-line text, never Markdown.
- **Park detection** (F11): `submit` decides `parked` from the submitted conversation's own `pi.live` (`isParked(live)`), never from the harness-wide `wake()`.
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
    - `fork_is_listed_task_owned_is_not`: a `fork()` of root appears in the list; a conversation a tool creates with task ownership does not.
    - `meta_and_admission_atomic`: with a storage commit failure injected (1a `debug_fail_storage_commits`) on a first submit, neither the title nor the input is stored.
    - `is_parked_cases` (`runtime-js/test/ui-feed.test.mjs`): a `sleeping` slot with no generation is parked; a `running` slot, a live `generation` or no `run` is not.
    - `submit_answered_while_other_parked` (F11): conversation B is parked on an approval; a hello turn in A returns `Answered`.
    - `load_earlier_pages_selected` (P18): with `debug_ui_window_min = Some(2)` and three turns in B, `load_earlier` while B is selected adds only B's entries.
    - `title_stripped` (F14): a first line `Hi\u{202E}there` gives the title `Hithere`.
    - `oversized_list_refused`: `debug_host_call("ui_conversations", {items: [501 rows]})` rejects `LimitExceeded`.
  - `ui/app.rs` unit test `old_forward_does_not_blank_new_live`: forward from channel 1 (generation 1), then from channel 2 (generation 2) with a live `busy: true`; drop channel 1's sender; `watch_live` still shows `busy: true`.
  - `ui_conversation.rs`: existing tests pass with `conversation_id` set to root's id.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm run build && cd ../core && cargo test -p pidroid-core --features test-hooks --test conversations --test ui_conversation --lib ui::app`. Expected: FAIL.
- [ ] **Step 3: Implement it.** Regenerate frb.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js ui && git commit -m "feat: conversation-meta and multiple conversations; guard live resets by agent generation"`.

### Task 11: Attachments and share-in, with images fitted by Pi Durable's `images/fit` and a host-backed `ImageProcessor`

> **Owner, 2026-11-28: share-in is deferred to after v1.** The SEND/SEND_MULTIPLE filters, the share route, `/inbox/shared` and their tests were removed in Task 11b; the composer's photo and document pickers stay. Task 11b also moved all image decoding (the Rust `image` crate and HEIF/AVIF through `ImageDecoder`) into the isolated converter process. Where this section describes share-in or decoding in the app process, Task 11b's report supersedes it.

> **As built (last batch, 2026-11-28; owner decision: option 1, `MediaMetadataRetriever`).** HEIC/HEIF and AVIF convert on Android. Task 11b found the platform decoder cannot run in the isolated converter (SELinux: no media services, no hwbinder for `isolated_app`), and Task 11b refused both. Now `ConvertClient` hands an image op whose bytes start with a HEIF/AVIF `ftyp` brand to `convert.PlatformImages` first: `MediaMetadataRetriever` (`setDataSource(MediaDataSource)` over the bytes Rust read, `METADATA_KEY_IMAGE_WIDTH`/`HEIGHT` checked against the converter's `MAX_PIXELS` (50 MP) before `getPrimaryImage(BitmapParams ARGB_8888)`, on its own thread within the call's deadline, one at a time, `close()`d). The container parse and the HEVC/AV1 decode run in the media server and codec processes (as MediaProvider's thumbnails do, AOSP `ThumbnailUtils.createImageThumbnail`); the app's code never parses the bytes. The returned `Bitmap` (already rotated by the retriever) is encoded as a quality-92 JPEG (the converter re-encodes it) with `Bitmap.compress` (our own pixels; a PNG is slower and a 50 MP one would pass the converter's 64 MiB input) and goes through the isolated converter's fit-and-encode like any JPEG; Rust's `image_prepare` reports `convertedFrom: image/heic|avif`. Declared size over 50 MP → "too large to prepare"; an unreadable file → undecodable. The desktop/CLI keeps refusing them: "image/heic images can be converted only by PiDroid on Android, not on the desktop". The composer's HEIC warning chip was removed. Surface media (Task 15) still does not show HEIF/AVIF (unchanged). Self-test `image_heif_avif` converts a 640×480 HEIC and AVIF, a 4000×3000 HEIC (decode about 125 ms, JPEG about 108 ms on the emulator) and a 2000×1500 AVIF. **Known limit:** on the API 36 emulator a single-image AVIF above about 2000 px a side (3840×2160 and 4000×3000 tested) decodes to no bitmap (the AV1 decoder's size limit), so it is left out as an image that could not be prepared; phones' hardware decoders may differ (Pixel item 33). Probe suite `mmrprobe` (report only): the retriever does not take JPEG, PNG, WebP or GIF at all (`setDataSource` fails), so it is no route for other formats.

**Upstream pattern** (pi-durable README "Tools", around lines 298–317; `dist/images/fit.d.ts`; `dist/tools/image-processor.d.ts`; `test/examples/47-fit-images.ts`; upstream-pi.md §1.1; 1d-R25):
- `fitImage(bytes, mimeType, imageLimits(model), processor)` fits an attachment **before submit**:
  - it reads the real type from the bytes;
  - it decodes every image, so a damaged one never reaches the transcript;
  - it returns `notes` for the model, or `{kind: "omitted", note}`.
- `imageLimits(model)` gives the model's limits; the default is 2000×2000 and 4.5 MB of base64.
- `createReadTool({ images: processor })` lets `read` shrink large images. Without a processor it **refuses** them, so today a large photo in `/files` cannot be read.
- `createFitImagesExtension(processor)` fits images in **every** tool result.
- `ImageProcessor` is a one-method interface, `prepare(bytes, mimeType, limits) → Promise<PreparedImage | undefined>`. Photon, upstream's processor, needs WebAssembly, which our QuickJS runtime lacks, so ours is a host call.

**Android side** (upstream-android-flutter.md P0-3, P1-4, §1.2, §3.1):
- **Kotlin keeps share-in and the pickers.** `receive_sharing_intent` (lesser-known), `image_picker` and `file_picker` enforce neither F2 nor F3, and would split share-in (Kotlin) from the pickers (Dart).
- **Staging files get generated names:** `File.createTempFile("att", null, stagingDir)`, never `DISPLAY_NAME` (the "Dirty Stream" guidance, developer.android.com, "Untrustworthy ContentProvider-provided filename"). The display name travels only as `name`, which Rust's `safe_name` sanitizes.
- **`<application android:intentMatchingFlags="enforceIntentFilter">`** comes with the new `SEND`/`SEND_MULTIPLE` filters (Android 16 "Safer Intents").
- **Photo picker:** `PickMultipleVisualMedia(8)`, matching the 8-attachment cap.
- **The host channel moves to Pigeon** (`pigeon` 30.0.4, flutter.dev, a dev dependency) as this task adds `pickAttachments` and the structured share route. Its output is committed and checked for staleness like frb's. `TaskQueue` replaces our single-thread executor; the `Routes` and `isPickedTarget` rules stay in the Kotlin implementation.

**Files:**
- Create:
  - Runtime: `runtime-js/src/builtins/attachments/{index.ts,package.json}`; `runtime-js/src/image-processor.ts` (the host-backed `ImageProcessor`).
  - Core: `core/pidroid-core/src/images.rs` (host fn `image_prepare`); `core/pidroid-core/tests/attachments.rs` (`[[test]]`, test-hooks).
  - Android: `ui/android/app/src/main/java/app/pidroid/Attachments.kt`.
  - Pigeon: `ui/pigeons/host.dart` (the Pigeon definition) and its committed output (`ui/lib/src/host_api.g.dart`, `ui/android/app/src/main/java/app/pidroid/HostApi.g.kt`).
- Modify:
  - Core: `Cargo.toml` (`image` with `default-features = false`, features `png`, `jpeg`, `gif`, `webp`, `bmp`, exact pin of the current 0.25.x); `ui/app.rs` (`import_attachment`, `submit_text` with attachments); `ui/api/mod.rs` (`import_attachment(kind: String, name: String, src: String)`); `jni/mod.rs` (`Native.importAttachment`); `tests/fixtures/host_table.txt`.
  - Kotlin: `Routes.kt` (`share:` never comes from an extra; Task 9); `ui/android/app/src/main/java/app/pidroid/core/Native.kt`; `HostChannel.kt` (now implements the Pigeon `HostApi`); `MainActivity.kt` and `AndroidManifest.xml` (filters `SEND`/`SEND_MULTIPLE` for `*/*`, `intentMatchingFlags`).
  - Runtime: `builtins/fs-tools/index.ts` (`createReadTool({images: processor})`); `harness-adapter.ts` (`submit` fits attachments; installs `createFitImagesExtension(processor)` right after `approvals`); `ui-feed.ts` (shapes the `pidroid.user-input` entry).
  - Dart and scripts: `ui/lib/host.dart`; `ui/lib/gateway/*.dart`; `ui/pubspec.yaml` (`pigeon: 30.0.4` dev); `scripts/test.sh` (the Pigeon staleness check).

**Interfaces:**
- Produces:

```rust
impl App {
    /// Moves `src` into /inbox/<kind>/<stamp>/<safe name>; kind "attachments" | "shared". F3: `src` must be a regular,
    /// non-symlink file directly inside <cache>/attachments-staging/ (opened with O_NOFOLLOW); anything else is Invalid.
    pub async fn import_attachment(&self, kind: &str, name: &str, src: &Path) -> Result<String /* VFS path */, AppError>;
    pub async fn submit_text(&self, text: &str, attachments: Vec<String>) -> Result<SubmitOutcome, AppError>;  // each under /inbox/attachments/ or /inbox/shared/, existing, at most 8
}
pub(crate) fn safe_name(name: &str) -> String;   // last path segment; NUL, control and Cf characters dropped; leading dots dropped; cut to 120 bytes at a char boundary; "" -> "file"
// host fn image_prepare {mimeType, limits: {maxWidth, maxHeight, maxBytes}} + one byte buffer
//   -> {data /* base64 */, mimeType, resized?: {from, to}} | {} when it cannot be decoded or made to fit.
// Decodes with the `image` crate (type sniffed from the bytes), applies EXIF orientation, scales to the limits, and re-encodes
// (PNG stays PNG while it fits; else JPEG at falling quality until the base64 fits maxBytes). Inputs over 64 MiB are refused.
```

```ts
// src/image-processor.ts
export const hostImageProcessor: ImageProcessor;   // prepare() = hostCall("image_prepare", …)
// builtins/attachments
export async function userContent(text: string, paths: string[], model: Model<Api>, env: ExecutionEnv, context: Context): Promise<UserInput>;
//   per path: bytes via env; fitImage(bytes, mime, imageLimits(model), hostImageProcessor) for image/* and unknown types:
//   fitted -> image block + its notes; omitted (or not an image) -> "Attached file: <path> (<bytes> bytes)" + the note.
//   content: [{type:"text", text: [text, ...notes, ...pathLines].join("\n")}, ...images]   (as example 47)
// submit with entry {kind: "pidroid.user-input", data: {attachments: paths}}, so the feed shows attachments from data
// section "attachments": "Files the user attaches or shares land in /inbox (read-only for you); read them with the read tool."
```

```kotlin
object Attachments {
  /** Copies [uri] into cacheDir/attachments-staging/ under File.createTempFile("att", null, dir) (P0-3); stops at 64 MiB + 1 and refuses.
   *  HEIF/HEIC/AVIF (which the Rust `image` crate cannot decode) are converted to JPEG with ImageDecoder (ALLOCATOR_SOFTWARE);
   *  every other type is copied byte for byte. Returns {name /* display name, sanitized by Rust */, path, mime}.
   *  F2: only content:// URIs whose authority is not one of PiDroid's own providers; file:, android.resource: and the rest are refused. */
  fun stage(ctx: Context, uri: Uri): JSONObject
  fun acceptable(uri: Uri, ownAuthorities: Set<String>): Boolean   // pure, unit-tested
}
// Pigeon HostApi (adds): pickAttachments(): List<StagedFile>   (PickMultipleVisualMedia(8) for media, OpenMultipleDocuments for files)
// share intents: staged files and EXTRA_TEXT -> route "share:" + {"text": …, "files": [{name, path, mime}]}
```

- [ ] **Step 1: Write the failing tests.**
  - `attachments.rs`:
    - `import_sanitizes_names` (Review Focus 2): names `../../policy/policy.db`, `a\u{202E}gpj.exe`, 300 bytes of emoji, `""` and `.hidden`. Each lands under `<data>/vfs/inbox/attachments/<stamp>/` with its `safe_name` (`policy.db`, `agpj.exe`, ≤ 120 bytes, `file`, `hidden`), and nothing is written outside that directory.
    - `image_reaches_model_fitted`: import a 4000×3000 JPEG and call `submit_text("what is this", [path])`. The mock's request carries one `image` block no larger than 2000×1500, and its text block holds upstream's resize note and `/inbox/attachments/…`.
    - `damaged_image_omitted`: a truncated PNG gives no image block; the text holds the omission note and the path line.
    - `file_is_a_path_line`: a `.pdf` gives the `Attached file:` line and no image block.
    - `read_tool_shrinks_large_image`: `read` of a 5 MB PNG in `/files` returns a fitted image instead of refusing.
    - `tool_results_fitted`: a test tool returning a 3000×3000 image block has it fitted by `createFitImagesExtension`.
    - `bad_attachment_paths_refused`: `/files/x`, `/inbox/../files/x`, a missing file and 9 attachments are each `Invalid` or `LimitExceeded`; nothing is submitted.
    - `oversize_import_refused`: 64 MiB + 1 is `Invalid`; the staged source is left for the caller to delete.
    - `import_refuses_outside_staging` (F3): a `src` of `<data>/db/harness.db`, a symlink inside the staging directory, and a file in a subdirectory of it are each `Invalid`, and nothing moves.
  - `images.rs` unit tests: `exif_rotation_applied`; `type_from_bytes` (a PNG named `.jpg` comes back `image/png`); `fits_max_bytes`.
  - Kotlin unit tests: `AttachmentsTest.refusesOwnAndFileUris` (F2: `file:///data/user/0/app.pidroid/…`, `content://app.pidroid.files/…` and `android.resource://…` are refused; `content://com.other.provider/x` is accepted); `AttachmentsTest.stagingNameIsGenerated` (a provider display name `../../x` leaves a staging file named `att*`, and `name` carries the display name).
  - Self-test (`device` suite) `share_in_refuses_own_files` (F2): a SEND intent whose stream is PiDroid's own FileProvider URI stages nothing.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test attachments --lib images` and the Gradle unit tests through `scripts/test.sh`. Expected: FAIL.
- [ ] **Step 3: Implement it.** `import_attachment` renames into place when source and target share a filesystem, else copies then deletes. Regenerate frb and the Pigeon output. Check on the emulator that `ImageDecoder` with `ALLOCATOR_SOFTWARE` compresses for the HEIF path (upstream-android-flutter.md §1.2).
- [ ] **Step 4: Verify.** Run `scripts/test.sh` (expected: PASS) and `scripts/emulator-selftest.sh device` (expected `SELFTEST DONE passed=5 failed=0 expected=5`).
- [ ] **Step 5: Commit.** Run `git add core runtime-js ui scripts && git commit -m "feat: attachments and share-in through /inbox; images fitted by pi-durable images/fit with a host processor"`.

### Task 12: Failed runs: Retry in the conversation and the Inbox, from `pi.live.runFailure` and `{type: "continue"}`

**Upstream pattern** (pi-durable README "Busy Conversations" (end) and "Failures and Recovery"; `test/examples/33-turn-limit-and-continue.ts`; `dist/harness/live.d.ts` `RunFailure`; upstream-pi.md §1.2; 1d-R20):
- `docs["pi.live"].runFailure` is durable conversation state. It holds `{taskId, inputs, reason, detail?, first?}` and says why the last run ended without an answer, until the next run starts.
- The documented retry: `snapshot(LiveDoc)`; if `run === undefined && runFailure !== undefined`, submit `{type: "continue"}`.
  - The submit throws `ConversationBusy` while the conversation is busy.
  - It ends `unanswered` with `nothing_to_answer` when there is nothing to do.
  - Items kept in `pi.inbox` are placed first and join the run (`dist/harness/types.d.ts`, the `continue` draft).
- `onReport` is fire-and-forget diagnostics; Durable does not persist reports.
- **Report task kinds:** a crash-looping run is reported as `task_interrupted` on **`pi.generation`**. There is no `pi.run` task; the built-in kinds are `pi.generation`, `pi.tool`, `pi.compaction` and `pi.submission-settled`. A crash-looping tool ends with a `restart_limit` error result, and the run goes on, so it gets no Retry.
- **`settings.afterFailedRun`** is set **explicitly to `"keep"`** (README "Queued inputs after a failed run"): inputs queued behind a failed run stay in `pi.inbox`, and Retry's `continue` places them. Nothing is withdrawn silently.

**Files:**
- Modify:
  - Runtime: `harness-adapter.ts` (`afterFailedRun: "keep"` in `HarnessSettings`; `onReport` triggers the check below; `retryConversation`); `entry.ts`.
  - Core: `agent.rs` (host fn `run_failed`; `Agent::retry_conversation`); `policy/mod.rs` (`NoticeKind::RunFailed`; `ALL` grows); `ui/inbox.rs` (copy); `ui/app.rs` (`retry_conversation`, `retry_notice`); `ui/api/mod.rs`.
  - Dart: `ui/lib/trusted/notice_card.dart`; `ui/lib/conversation/conversation_page.dart` (a **Retry** button under `Last run failed: …` while not busy); `ui/lib/gateway/*.dart`; `ui/test/fake_gateway.dart`.
  - Fixtures: `tests/fixtures/host_table.txt`.
- Test: `core/pidroid-core/tests/retry.rs` (`[[test]]`, test-hooks), `ui/test/inbox_test.dart`, `ui/test/conversation_test.dart`

**Interfaces:**
- Produces:

```ts
retryConversation(conversationId: string, requestId: string): Promise<SubmitOutcome>;
// snapshot(LiveDoc); run present -> throws "Busy: …"; no runFailure -> throws "Nothing to retry"; else submit {type:"continue", requestId}
// onReport(task_interrupted | task_faulted naming a conversation): snapshot that conversation's LiveDoc; if run === undefined and
//   runFailure.reason ∈ {interrupted, restart_limit, faulted}: hostCall("run_failed", {conversationId, taskId: String(runFailure.taskId), reason})
```

```rust
// host fn run_failed {conversationId, taskId, reason} -> {}: adds a RunFailed notice, deduped by taskId (one per failed run).
//   reason must be one of the three; conversationId ^[A-Za-z0-9_-]{1,64}$ (F5: no free runtime text reaches the card)
impl App {
    pub async fn retry_conversation(&self, conversation_id: &str) -> Result<(), AppError>;   // Busy -> Invalid("The conversation is busy. Try again when it is idle.")
    pub async fn retry_notice(&self, id: i64) -> Result<(), AppError>;                       // only RunFailed; retries its conversation, then dismisses
}
```

- **Notice copy** (exact; replaces the `TaskFaulted` row in Global Constraints):

  | Kind | Title | Body |
  |---|---|---|
  | `RunFailed` | `A reply was cut off` | per reason: `interrupted`: `PiDroid stopped while the model was answering, and its retries ran out.`; `restart_limit`: `The reply kept crashing PiDroid and was stopped.`; `faulted`: `The reply stopped because of an error.` Then: ` Retry it, or dismiss.` |

- [ ] **Step 1: Write the failing tests.**
  - `retry.rs`:
    - `interrupted_run_offers_retry`: make root's run end with `runFailure.reason` `interrupted`: the mock stalls, the agent is killed and restarted, and the 1a retry budget runs out. The inbox has one `RunFailed` notice whose body is the `interrupted` text, and `watch_live` shows the failure.
    - `report_without_failure_adds_nothing`: a `task_interrupted` report on `pi.tool` for a run that went on adds no notice.
    - `retry_continues_conversation`: a root submit that ends `Unanswered` (the mock answers 500 until the retries end); the mock switches to hello; `retry_conversation(root)` gives the conversation the fixture's answer.
    - `retry_places_kept_inputs`: an input queued behind the failed run is answered by the retry (`afterFailedRun: "keep"`).
    - `busy_and_nothing_to_retry`: `retry_conversation` on a running conversation is `Invalid` (busy); on one with no failure, `Invalid` (`Nothing to retry`).
    - `run_failed_args_checked`: a `reason` `oops` and a `conversationId` with `<` are refused.
    - `retry_other_kinds_invalid`: `retry_notice` on a `BudgetCap` notice is `Invalid`.
  - `inbox_test.dart` `run_failed_has_retry`: the notice shows **Retry** (inside `TrustedFrame`) and **Dismiss**; **Retry** calls `retryNotice(id)`; an `invalid` error shows its message.
  - `conversation_test.dart` `retry_under_failure`: `live.failure` set and `busy` false shows **Retry**, which calls `retryConversation(conversationId)`; `busy` hides it.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test retry` and `cd ui && flutter test test/inbox_test.dart test/conversation_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement it.** `diag_report` keeps feeding the report ring (1a) and adds no notice itself. Regenerate frb.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js ui && git commit -m "feat: Retry for failed runs from pi.live.runFailure, in the conversation and the Inbox"`.

### Task 13: Tool views from the built-ins' manifests to the UI; stamping every result

**Stamping results the Harness writes itself** (pi-durable README "Hooks": `afterTool` "sees every result a tool task writes, also the error results the Harness writes itself"; README "Tools": `details` is the channel for UIs; upstream-pi.md §1.4; 1d-R22).
- Results our gate blocked (every `CapabilityDenied`/`CapabilityRequired` row), invalid arguments, interrupted, restart-limit and aborted results never pass through `execute`, so the Task 1 wrapper never stamps them.
- **The fix:** `installBuiltin` also records a tool-name → `{ext, ver}` map. A last-installed `pidroid-stamp` extension's `afterTool` hook stamps any result whose `details` lacks `_pidroid`. Its hook result follows Pi Durable 1.6.1's hook result shapes (Task U).
- The `execute`/`api.details` wrapper stays for live slots.

**Files:**
- Modify: `runtime-js/src/builtins/install.ts` (the name map), `runtime-js/src/builtins/stamp/{index.ts,package.json}` (new, installed last), `runtime-js/src/harness-adapter.ts`, `runtime-js/build.mjs` (writes `dist/tool-views.json` after checking each view with `validatePayload`), each built-in's `package.json` (views from Tasks 7–9, P11; `fs-tools` declares `read`, `write`, `edit` with icon `file` and summary `{args.path}`), `ui-feed.ts` (tool results and slots carry `ext`, `ver` from `details._pidroid`, lifted **before** the `MAX_UI_JSON` cut can drop `details`, F13/P2), `ui/conversation.rs` (`FeedEntry`/`FeedSlot` accept `ext`, `ver`; `UiToolCall` and `UiSlot` gain them), `a2ui.rs` (`TOOL_VIEWS`, `tool_views()`), `ui/app.rs`, `ui/api/{mod,types}.rs`, `ui/lib/gateway/*.dart`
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
  - `tool_views.rs`: `embedded_views_valid` (every view's `components` passes Rust's shape and size checks, its icon is in the fixed set, and its summary placeholders start `args.` or `details.`); `write_row_carries_stamp` (the tool-write turn's `Tool` item has `ext == Some("fs-tools")` and `ver == Some("1.0.0")`); `blocked_row_carries_stamp` (a `write` the gate blocks with `CapabilityDenied` still carries the `fs-tools` stamp).
  - `runtime-js/test/tool-views.test.mjs` `invalid_view_fails_build`: a fixture view with a `Chart` component makes the collection step throw an error naming the tool.
  - `ui-feed.test.mjs` `stamp_lifted`: a tool result with `details._pidroid` yields `ext` and `ver` on the entry; `stamp_survives_cut`: with 100 KiB details (dropped by the cap), `ext` and `ver` are still set.
  - `ui/conversation.rs` `slot_carries_stamp`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm test && npm run build && cd ../core && cargo test -p pidroid-core --features test-hooks --test tool_views --lib ui::conversation`. Expected: FAIL.
- [ ] **Step 3: Implement it.** Regenerate frb.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js ui && git commit -m "feat: built-in tool views embedded, validated, and joined to stamped rows"`.

### Task 14: Chat in Flutter: inline surfaces, tool views, Pin to Home, the frame height cap and the conformance fixtures

**Files:**
- Create: `ui/lib/conversation/inline_surface.dart`, `ui/lib/conversation/tool_view.dart`, `ui/test/inline_surface_test.dart`, `ui/test/tool_view_test.dart`, `ui/test/a2ui_conformance_test.dart`, `ui/test/markdown_subset_test.dart`, `ui/test/agent_frame_test.dart`
- Modify: `ui/lib/agent_frame.dart` (height cap), `ui/lib/safe_markdown.dart` (inside surfaces, link text renders unstyled, per upstream `markdown_subset.yaml`), `ui/lib/home/surface_view.dart` (takes wire messages as well as a stored surface), `ui/lib/conversation/{conversation_page,tool_row,overlay}.dart`, `ui/test/fake_gateway.dart` (or wherever the fake lives)

**Interfaces:**
- Consumes: `UiToolCall.details_json` with `messages`/`surfaceIds` (Task 5); `Gateway.toolViews()` (Task 13); `Gateway.pinSurface(UiSurfaceInput{…, surfaceKey, conversationId})` (Task 3).
- Produces:

```dart
/// The surfaces of a conversation: for each surfaceId, the latest render_ui call that created it.
Map<String, String> latestSurfaceCalls(UiConversation conv);         // surfaceId -> call_id
class InlineSurface extends StatefulWidget {                           // one surface from one call's messages, in an AgentContentFrame, with a Pin button outside the frame
  const InlineSurface({super.key, required this.surfaceId, required this.messages, required this.conversationId, required this.gateway});
}
UiSurfaceInput pinInput(SurfaceModel model, String surfaceId, String conversationId);   // components from upstream ComponentModel.toJson() (v1.0 keys, @-prefixed metadata kept) and the surface's current data model (edits included); upstream-a2ui.md P3 "Surface storage"
String renderSummary(String pattern, Object? args, Object? details); // the summary rule (Global Constraints)
class ToolViewSurface extends StatelessWidget { const ToolViewSurface({super.key, required this.view, required this.call, required this.status}); }
```

- **Rows:**
  - A `render_ui` row whose call is the latest for each of its surfaces shows an `InlineSurface` per surface id. An older call shows the line `Replaced below` instead. A `render_ui` error row stays a fallback row.
  - Rows with a view show its `display_name`, its icon and the `renderSummary` line. Their `components` (if any) render in a `ToolViewSurface` inside an `AgentContentFrame`, in place of the collapsed output, which stays under "Details".
- **Pin:** the **Pin to Home** button sits below the frame, in PiDroid chrome. It calls `pinSurface`, then shows the snackbar `Pinned to Home`. A component Rust refuses shows the error message.
- **Height cap** (1c carry-over, before actions are forwarded in Task 16): `AgentContentFrame` constrains its child to the cap in Global Constraints and scrolls inside it. The frame's border and the trusted chrome around it stay on screen.

- [ ] **Step 1: Write the failing tests.**
  - `a2ui_conformance_test.dart` (upstream data, Task 5; 1d-R18):
    - `upstream_examples_render`: each of the 43 `core/schema/a2ui/upstream/examples/*.json` renders through `pidroidCatalog()` in an `InlineSurface` with no `BrokenSurface`. Upstream runs the same set against `basicCatalog` (`a2ui_flutter-0.5.0/test/catalog/basic/examples_test.dart`); this run catches regressions in PiDroid's Modal, Button, media and DateTimeInput overrides.
    - `e2e_scenarios_render`: each `upstream/e2e/*.yaml` `expectWire` renders, its `uiOps` apply, and its `expectDataModel` holds (`expectOutbound` is Task 16's).
    - `pidroid_overrides`: each `core/schema/a2ui/fixtures/*.json` renders and shows its `expectText`. Extend `inline_modal.json`'s `expectText` with the modal's content text (`Shipped on 2026-11-20`), checked after tapping the trigger, so the test tells the inline Modal from an overlay.
    - Goldens for two upstream examples (`goldens/example_<name>.png`).
  - `markdown_subset_test.dart`: the 7 cases of `upstream/markdown_subset.yaml` against `SafeMarkdown` as surfaces use it. Image syntax may show the 1c placeholder box with its alt text, a recorded divergence: upstream renders only the alt text. A link renders as plain text with no target, and raw HTML renders as text.
  - `inline_surface_test.dart`: `latest_call_wins` (two calls for `main`: the first row shows `Replaced below`); `pin_sends_current_state` (type into a `TextField` bound to `/name`, tap **Pin to Home**: `pinSurface` gets `surfaceKey: 'main'`, the conversation id and data containing the typed text); `pin_button_outside_frame` (the button has no `AgentContentFrame` ancestor).
  - `tool_view_test.dart`: `summary_pattern` (`{args.url}` with args `{url: "https://x"}` gives `https://x`; a missing key gives empty text; 300 characters are cut to 120); `view_renders_details` (the web-fetch view shows `200` and `text/html`); `own_extension_view_wins`; `no_view_falls_back`.
  - `agent_frame_test.dart` `frame_caps_height`: a 3,000 dp child on an 800 dp screen gives a frame ≤ 480 dp tall whose bottom border is visible, and the child scrolls.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd ui && flutter test`. Expected: FAIL.
- [ ] **Step 3: Implement it.** Generate the goldens with `--update-goldens` once right, and commit them.
- [ ] **Step 4: Verify.** Run `cd ui && flutter test && flutter analyze`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add ui && git commit -m "feat: inline render_ui surfaces, tool views, Pin to Home and capped agent boxes"`.

### Task 15: Media and links in surfaces: `Image`, `Video`, `AudioPlayer` through Rust; `openUrl` and `open_url` behind `device:intents.open`; upstream `DateTimeInput`

Owner decision (2026-11-27): media come back, but Flutter never fetches anything itself. G2: opening a URL uses the spec's capability `device:intents.open` with the URL as its target, on the one approval path (pending approvals, the trusted `ApprovalCard`, `answer_approval`).

- **Media sources:** a VFS path (`/files`, `/inbox`, `/resources`, `/shared`, `/workspace`), read by Rust under normal fs grants, or an `http(s)` URL fetched by Rust egress (`net:` grants, SSRF filter, redirects re-checked).
- **Transport:** Rust stages each source as a file in the app cache, and Flutter shows that local file: `Image.file`, or `VideoPlayerController.file` for video and audio (progressive playback only). a2ui_flutter's `Video` and `AudioPlayer` both use its `MediaPlayer`, built on `video_player`, which only accepts `http(s)` URLs. PiDroid therefore keeps a copy that takes a staged file (Apache-2.0 header kept). No new audio package is needed.
- **Media URL rules from the spec** (`a2ui/catalogs/basic/v1/basic_catalog_implementation_guide.md`, "Media URLs (Image, Video, AudioPlayer)"; upstream-a2ui.md P2 "Media"; 1d-R27). Dart applies them cheaply, before any gateway call:
  - trim first;
  - accept only `http:`, `https:` (with `scheme://host`), `data:` and relative paths; a PiDroid VFS path counts as relative;
  - reject `//host`, counting `\` as `/` and ignoring tab, CR and LF;
  - **render nothing, with no error,** for anything else.
- **`data:` URLs are supported:** Rust decodes them (base64 or percent-encoded), then applies the same sniffing allowlist, capped at 16 MiB for every kind. Nothing is fetched.
- **`Image` layout:** `PidroidImage` copies upstream's `variant` and `fit` handling from `a2ui_flutter-0.5.0/lib/src/catalog/basic/image.dart`: `icon`, `avatar`, `smallFeature`, `largeFeature`, `header`; default fit `fill`, `cover` for `header`. Pinned surfaces look as they do upstream.
- **The `MediaPlayer` copy is temporary:** it is kept until a2ui_flutter offers a source hook. An upstream request (a `MediaPlayer` controller factory or source resolver) is filed and its link recorded in the plan's Rulings; the copy goes when it lands. Video keeps `video_player`'s default of no background playback and pauses on `AppLifecycleState.paused` (Android 17 background-audio hardening; upstream-android-flutter.md §1.4).
- **No prompt:** media loading never asks (spec §7.3: "renderer fetches never prompt"). A refused source shows a placeholder naming the origin or path, and the broker's refusal adds the usual `CapabilityRequired` notice. From that notice, 1c's Inbox can grant the capability for 1 hour or always.
- **`DateTimeInput`** is the upstream component, picker included (owner: a constrained component). *Checked in a2ui_flutter 0.5.0:* `_pick` shows Material's `DatePickerDialog`/`TimePickerDialog` with no agent text (no `helpText`, label or button text is passed). Only the initial date and the min/max range come from the agent. The dialog opens on the root navigator, so it covers the whole screen, trusted chrome included. Accepted per owner (1d-R11).
- **Opening URLs (G2):**
  - **Capability and grants:** `device:intents.open` with args `{url}`, ask by default. **Every URI scheme is allowed** (owner, 2026-11-27): `https`, `mailto`, `tel`, `geo`, app schemes and the rest. Every open goes through the approval card showing the exact URI; Rust checks only that it parses as an absolute URI of at most 8 KiB with no control or `card_unsafe` characters.
    - **`Once`:** a lease, as for any approval.
    - **`1 hour` / `Always`:**
      - For `http(s)`, a grant on the URL's **origin**, through a new grant target `Target::Origin(String)` that covers a `device:intents.open` request whose `args.url` is on that origin.
      - For any other scheme, the exact URI (`Target::Exact`), since such URIs have no meaningful origin.
    - **Deny for `1 hour` / `Always`:** capability-wide, as today.
  - **The card** shows `scheme` first. For `http(s)` the `origin` follows (bold, as for `net`, against look-alike hosts). Then comes `url`, the exact URI in full.
  - **The tool path:** the device built-in's `open_url {url}` declares `{kind:"device", op:"intents.open", args:{url}}` and parks on the card like any tool.
  - **The surface path:** a surface `openUrl` call reaches `App::open_link(url)`.
    - **Check:** Rust checks the request with no lease. On allow it opens at once; on deny it refuses.
    - **On ask:** Rust creates a pending approval with `Broker::gate` under a synthetic task id `ui-open:<16 hex>`, tool `openUrl`, and keeps the URL for that id. At most one is outstanding: a new ask cancels the old one with `cancel_task`.
    - **The card** shows like any approval (Inbox, notification, and a dialog the shell opens at once).
    - **The answer:** when `App::answer_approval` allows an approval whose task id starts `ui-open:`, `App` authorizes with that id as the call (so a `Once` lease covers it), calls the device, then ends the task (`broker_task_ended` equivalent). These answers are never delivered to the runtime: `deliver_answer` marks them delivered directly.
  - **Kotlin** (owner, 2026-11-27): `DeviceProvider` op `intents.open` builds `Intent(Intent.ACTION_VIEW, Uri.parse(url))` and only that.
    - It never builds `ACTION_CALL`, `ACTION_SENDTO`, `Intent.parseUri` (no `intent:` parsing into extras or components), or any other direct-action intent.
    - Flags: an explicit `FLAG_ACTIVITY_NEW_TASK`; no `FLAG_GRANT_*`, no component, no category.
    - "No app can open this" is `ActivityNotFoundException` (and `FileUriExposedException` for `file:`). It comes back as `{"error":"No app on this device can open <scheme>: links."}`, which the tool returns, and which the surface path shows in a snackbar. Task 9's background-notification fallback applies, its intent identified `open:<16 random hex>` (P0-2). `startActivity` needs no `<queries>`.
  - **Kotlin, not `url_launcher`:** one Rust-gated path serves both the tool and the surface, from the background too (upstream-android-flutter.md §1.3).
  - **The surface `openUrl` callback** relies on upstream's own checks:
    - a2ui_core checks the scheme (http, https, mailto, tel) and calls only from an action within a user activation (`a2ui_core-0.9.0/lib/src/basic_catalog/function_support.dart` L31–36, L283–320; a2ui_flutter README "Security").
    - Our callback re-checks neither and refuses no scheme: everything upstream passes goes to `openLink` and the approval card (owner, 2026-11-27).
    - The spec's http/https-only rule (`basic_catalog_implementation_guide.md`, "`openUrl`") is knowingly relaxed (1d-R28).

**Files:**
- Create: `ui/lib/media/{pidroid_image,pidroid_media_player}.dart`, `core/pidroid-core/src/media.rs`, `core/pidroid-core/tests/media.rs`, `core/pidroid-core/tests/open_url.rs` (both `[[test]]`, test-hooks), `ui/test/media_test.dart`, `ui/test/open_url_test.dart`
- Modify:
  - Broker: `broker/grants.rs` (`Target::Origin`, its `covers` rule, and minting it from a `device:intents.open` answer for `1 hour`/`Always`); `broker/capability.rs` (device card fields for `intents.open`: `origin` first, then `url`).
  - Agent and app: `agent.rs` and `app.rs` (`AgentConfig::cache_dir`: 1b already points `TMPDIR` at the app cache, so Android passes `cacheDir` and tests a tempdir; `deliver_answer` skips `ui-open:` tasks).
  - Device: `device.rs` (op `intents.open`); `runtime-js/src/pidroid/device.ts` (`open`); `builtins/device/index.ts` and `package.json` (`open_url`, view icon `open`, summary `{args.url}`).
  - Kotlin: `DeviceProvider.kt` (`intents.open`).
  - UI core: `ui/app.rs`, `ui/api/{mod,types}.rs`.
  - Dart:
    - `ui/lib/catalog.dart`: `pidroidCatalog({required OpenUrlCallback openUrl, required Gateway gateway, required String locale})`, built per surface host, passing `locale` and `openUrl` on to upstream's `basicCatalog(locale:, openUrl:)` (Task U adds the locale). Image, Video and AudioPlayer get the PiDroid builders, the `DateTimeInput` override is removed, and `openUrl` is set.
    - `ui/lib/shell.dart`: shows the approval dialog for an `ask`.
    - `ui/lib/gateway/*.dart` and `ui/test/fake_gateway.dart`.
    - `ui/pubspec.yaml`: `video_player: 2.14.1` direct, matching `pubspec.lock`.
  - A2UI: `builtins/a2ui/catalog.ts` (`PIDROID_NOTES`); `ui/test/catalog_test.dart`.

**Interfaces:**
- Produces:

```rust
// media.rs
pub enum MediaKind { Image, Video, Audio }
pub struct StagedMedia { pub path: PathBuf, pub mime: String, pub bytes: u64 }
/// `src` is an absolute VFS path or an http(s) URL. Authorizes on every call (no call id, no lease, never parks; F8),
/// then reuses <cache>/media/<sha256(src)>.<ext> if it exists, else reads or fetches. F7: the type comes from the magic
/// bytes, not the Content-Type or the extension, and must be on the allowlist png/jpeg/gif/webp (Image) or
/// mp4/webm/ogg/mp3/m4a/wav (Video, Audio); a playlist or manifest (HLS/DASH) is WrongType. The file is written with
/// the sniffed type's extension.
pub async fn stage(agent: &Agent, src: &str, kind: MediaKind) -> Result<StagedMedia, MediaError>;
pub enum MediaError { Refused(String /* capability */), TooLarge, WrongType(String), Failed(String) }
// caps (O4): image 16 MiB, video/audio 64 MiB; one tokio Semaphore(4); cache ≤ 512 MiB, oldest evicted at start and after each stage
```

```rust
// broker/grants.rs
pub enum Target { Any, FsPrefix(String), Exact(Params), /* + */ Origin(String) }   // Origin: only for device:intents.open; covers args.url on that origin
// ui/api/types.rs
pub struct UiMedia { pub path: String, pub mime: String }
pub struct UiOpenLink { pub status: String /* "opened" | "ask" | "denied" */, pub approval_id: Option<String> }
impl App {
    pub async fn media(&self, src: &str, kind: MediaKind) -> Result<UiMedia, AppError>;   // Refused -> AppError code "refused", message = the capability
    pub async fn open_link(&self, url: &str) -> Result<UiOpenLink, AppError>;             // any absolute URI, ≤ 8 KiB; "ask" carries the pending approval's id
}
```

```dart
class PidroidImage extends StatefulWidget { const PidroidImage({super.key, required this.src, required this.gateway, this.description, this.fit, this.variant}); }
bool acceptableMediaUrl(String raw);   // the spec's media URL rules; false -> render nothing
// Image.file(..., cacheWidth: min(2048, 2 × the laid-out width)), so an image bomb is never decoded at full size
class PidroidMediaPlayer extends StatefulWidget { const PidroidMediaPlayer({super.key, required this.src, required this.gateway, required this.kind, this.posterSrc}); }
// openUrl callback: gateway.openLink(url); on "ask" the shell shows the pending approval's ApprovalCard (1c) in a dialog
```

- **Placeholders** (exact): `Not allowed to load media from <origin>. Allow it in the Inbox.`; `<path> is not readable.`; `Too large to show.`; `Can't show this media.`
- **`PIDROID_NOTES`** gains (exact): `\nImage, Video and AudioPlayer take an https URL or a PiDroid file path (/files/…, /inbox/…, /resources/…, /shared/…, /workspace/…). PiDroid loads them only from origins and folders the user allowed; otherwise a placeholder shows.\nopenUrl asks the user before it opens an http(s) link in another app.`
- **`request_grant`** can ask for a lasting `device:intents.open` grant, just as for `net:`, and its card shows the same fields.

- [ ] **Step 1: Write the failing tests.**
  - `media.rs`:
    - `granted_url_staged`: with an always-grant on the mock origin, `media(url, Image)` returns a file under `<cache>/media/` with the served bytes.
    - `ungranted_origin_no_egress` (spec §10, "surface image beacons"): with no grant, `media` is `Refused("net:<origin>")`, the mock records **no** request, no approval is created, and one `CapabilityRequired` notice exists.
    - `revoked_grant_not_served_from_cache` (F8): stage, revoke the grant, then `media` again is `Refused`.
    - `vfs_path_staged_with_fs_grants`: `/files/pic.png` is staged; `/shared/t/x.png`, with no tree, is refused.
    - `private_address_blocked`: a granted hostname resolving to `10.0.0.1` gives `Failed` with `SsrfBlocked`.
    - `manifest_refused` (F7): an HLS playlist served as `video/mp4` is `WrongType`, and a PNG served as `text/html` is staged as `.png`.
    - `caps`: a 17 MiB image is `TooLarge`.
    - `cache_evicts_oldest`: with a test cap of 1 MiB, the oldest staged file is removed.
  - `open_url.rs` (`RecordingDevice`):
    - `ask_then_once_opens_without_lasting_grant`: `open_link` returns `ask` with an id; `pending_approvals` holds it, with task id `ui-open:…`, tool `openUrl`, and fields `origin` then `url`. `answer_approval(id, Allow(Once))` records one device call. A second `open_link` asks again.
    - `always_is_per_origin`: after `Allow(Always)` for `https://a.example/x`, `open_link("https://a.example/y")` returns `opened`, and `https://b.example/` still asks.
    - `notification_answer_opens`: answering through the 1c notification path (`Native.answerApproval` equivalent, `App::answer_approval`) opens too.
    - `one_outstanding_ask`: a second ask cancels the first approval.
    - `not_delivered_to_runtime`: after the answer, `undelivered()` is empty and the runtime got no signal.
    - `all_schemes_ask`: `mailto:a@b`, `tel:1`, `geo:0,0` and `intent://x#Intent;end` each create an approval whose fields are `scheme`, then `url` with the exact URI, and no `origin`. After `Allow(Once)` the device receives exactly that URI.
    - `non_http_always_is_exact`: `Allow(Always)` on `mailto:a@b` makes the same URI open directly next time, while `mailto:c@d` still asks.
    - `malformed_refused`: a relative `x/y`, 8 KiB + 1, and a URI holding U+202E are `Invalid`, with no approval.
    - `data_url_staged`: a `data:image/png;base64,…` source is staged after sniffing; a `data:` HTML document is `WrongType`.
    - `tool_open_url_card`: the `open_url` tool parks with capability `device:intents.open` and fields `op`, `origin`, `url`.
  - `media_test.dart`, with a fake gateway serving a file from the test assets:
    - `image_from_staged_file`;
    - `refused_shows_placeholder` (the exact text);
    - `never_fetches` (the 1c `HttpOverrides` that fails the test on any request stays green with `http` sources);
    - `media_url_rules`: `  https://a.example/x.png ` (trimmed), `data:image/png;base64,…` and `/files/a.png` are accepted. `//evil.example/x`, `\\\\evil.example\\x`, `ht\ttps://x`, `javascript:x` and `file:///x` render nothing and call no gateway method.
    - `image_variants_match_upstream`: for each variant, the laid-out size and fit equal upstream `buildImage`'s for the same props.
    - `video_uses_file_controller` (the player gets a `file` data source).
  - `open_url_test.dart`: `mailto_goes_to_approval` (a surface `openUrl` to `mailto:x@y` calls `openLink` with exactly that URI); `no_app_error_shown` (an `openLink` error shows its message); `surface_link_asks_in_trusted_card` (a surface `Button` with `openUrl` calls `openLink`; an `ask` result shows an `ApprovalCard` inside `TrustedFrame`, and **Allow** calls `answerApproval(id, allow: true, scope: once)`); `card_content_from_rust_only` (the card's fields equal the approval's fields from the fake inbox, not the surface's arguments).
  - `catalog_test.dart` `upstream_date_time_input`: the catalog's `DateTimeInput` builder is upstream's, and tapping it opens a `DatePickerDialog`.
  - Task 5's `a2ui.test.mjs` `media_rules_in_skill`: `guidelines.md` contains the new `PIDROID_NOTES` lines.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test media --test open_url`, then `cd ../ui && flutter test test/media_test.dart test/open_url_test.dart test/catalog_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement it.** Regenerate frb. Rebuild runtime-js so the skill's guidelines carry the new notes.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`, then `scripts/emulator-selftest.sh device`. Expected: PASS, with the `device` suite gaining `open_builds_view_intent`: for `https:`, `tel:` and `intent:` URIs the intent is `ACTION_VIEW` (never `ACTION_CALL`) with `FLAG_ACTIVITY_NEW_TASK`, no grant flags and no component; an unknown scheme `pidroid-nothing:x` returns the no-app error. Expected line: `SELFTEST DONE passed=6 failed=0 expected=6`, counting Task 11's `share_in_refuses_own_files`.
- [ ] **Step 5: Commit.** Run `git add core runtime-js ui && git commit -m "feat: media in surfaces through Rust; openUrl and open_url behind device:intents.open; upstream DateTimeInput"`.

### Task 16: A2UI actions and renderer errors become turns, on upstream's renderer→agent path

**Upstream path** (upstream-a2ui.md P1 "Actions"; 1d-R19). PiDroid adds only its boundary: Rust caps, host context and data framing.
- **Dart:** each surface host's processor is `MessageProcessor(outboundListener: …, unifiedOutbound: true)`. The listener gets every `ActionMessage`, every processing `ErrorMessage` and the RPC messages (`a2ui_core-0.9.0/lib/src/processing/processor.dart` L181–205, `_forwardAction` L712).
- **The wire action (v1.0)** is `{name, surfaceId, sourceComponentId, timestamp, context, userMessage?, metadata?}` (`@a2ui/web_core/src/v1_0/schemas/renderer_to_agent.json`). `userMessage` is "the message shown on the user's behalf".
- **Runtime:** `RendererToAgentMessageProcessor({catalogs, onAction, onError})` from `@a2ui/agent` (`node_modules/@a2ui/agent/README.md`, "Agent functions").
  - It checks each message against the v1.0 schema.
  - It answers `callAgentFunction` itself. We declare no agent functions, so that is an error reply and never a turn.
  - It routes actions and errors to the callbacks.
- **Turn content:** the upstream guide's `{"a2ui": {"messages": [message]}, "metadata": {…}}` (`a2ui/docs/.../guides/agent-integration.mdx`, Step 4). Renderer errors also go back to the model, at most 2 error turns in a row (`a2ui_flutter-0.5.0/example/lib/chat_session.dart` L28–45, L285–350, `maxErrorTurns`).

**Files:**
- Modify:
  - Core: `ui/app.rs` (`submit_ui_message`), `ui/api/{mod,types}.rs`, `agent.rs` (`Agent::submit_ui_message`).
  - Runtime: `harness-adapter.ts` and `entry.ts` (`submitUiMessage`); `builtins/a2ui/index.ts` (the processor and the turn); `ui-feed.ts` (shapes `pidroid.ui-action` and `pidroid.ui-error` entries).
  - Dart: `ui/lib/home/surface_view.dart`; `ui/lib/conversation/{inline_surface,tool_view}.dart`; `ui/lib/gateway/*.dart`; `ui/test/fake_gateway.dart`.
- Test: `core/pidroid-core/tests/actions.rs` (`[[test]]`, test-hooks), `ui/test/actions_test.dart`, `runtime-js/test/ui-feed.test.mjs`, `runtime-js/test/a2ui.test.mjs`

**Interfaces:**
- Produces:

```rust
pub struct UiRendererMessage {
    pub surface_key: String,               // a pinned-surface key (^[A-Za-z0-9_-]{1,64}$) or "tool:" + a call id ≤ 256 bytes (P6)
    pub conversation_id: Option<String>,
    pub message_json: String,              // the ActionMessage or ErrorMessage toJson(), opaque to Rust
}
impl App { pub async fn submit_ui_message(&self, m: UiRendererMessage) -> Result<SubmitOutcome, AppError>; }
// Rust checks: message_json ≤ 16 KiB, a JSON object with "version" == "1.0" and exactly one of "action" / "error";
// action.name ≤ 128 bytes. Conversation: the given one, else the selected one, else root. Request id "act_" + 16 random hex.
// Errors only from inline surfaces of the selected conversation; Home and tool-view errors are logged in debug builds (no turn).
```

```ts
submitUiMessage(conversationId: string, surfaceKey: string, message: JsonObject, requestId: string): Promise<SubmitOutcome | { status: "dropped" }>;
// RendererToAgentMessageProcessor({catalogs: [pidroidCatalog().transformedCatalog], onAction, onError}); a message it rejects or answers itself -> "dropped"
// onAction -> {type:"input", whenBusy: "followUp", content: "<ui_action>" + JSON.stringify({a2ui:{messages:[message]}}) + "</ui_action>",
//              entry: {kind: "pidroid.ui-action", data: {surfaceKey, name, userMessage?}}}
// onError  -> the same with <ui_error> and kind "pidroid.ui-error", unless the last 2 user-side entries of that conversation are already
//             pidroid.ui-error entries (upstream maxErrorTurns = 2) -> "dropped"
// ui-feed: a pidroid.ui-action entry is a user item with text = userMessage, else "Action: <name>"; a pidroid.ui-error entry is "Surface error: <code>"
```

- **The framing (F12)** stays: the tag marks the content as data written by an agent-made surface, and the a2ui skill (Task 5) says so. `whenBusy: "followUp"` is explicit (pi-durable README, "Busy Conversations").
- **`sendDataModel`** is not used in 1d: a form's data travels through the action's `context` bindings. This keeps turns small and within the 16 KiB cap.
- **Dart:** Home `SurfaceView`, `InlineSurface` and `ToolViewSurface` send `ActionMessage.toJson()` / `ErrorMessage.toJson()` as `message_json`, with the host context. Home actions use the row's `conversationId`; inline ones use their conversation's id; a tool view's surface key is `tool:<callId>`. A refusal shows a snackbar. Function calls stay in the renderer (1c). Spec §7.6 enables view actions only while the stamped extension is loaded; in 1d every view belongs to a built-in, which is always loaded.

- [ ] **Step 1: Write the failing tests.**
  - `actions.rs`:
    - `action_starts_turn`: `submit_ui_message` with an `ActionMessage` for `save` with context `{"n":1}` and `userMessage` `Saved it`. The mock's request carries `<ui_action>{"a2ui":{"messages":[…]}}</ui_action>`, holding that message, and the feed shows `Saved it`.
    - `message_caps`: a 17 KiB message, a `version` `0.9` message, a message with both `action` and `error`, a 129-byte name, and the key `tool:` followed by 257 bytes are each `Invalid`; `tool:call_1` is accepted.
    - `home_action_goes_to_its_conversation`: a surface pinned with conversation B; its action runs in B while A is selected.
    - `error_turns_capped`: three renderer errors in a row from one inline surface give two `pidroid.ui-error` turns, and the third is dropped.
    - `agent_function_call_is_not_a_turn`: a `callAgentFunction` message gives no turn.
    - `update_surface_data_scoped` (F12; the `TODO(Task 16)` in `builtins/a2ui/index.ts`): `update_surface_data` passes the calling conversation's id to `pidroid:surface` `update`, so a call from conversation A changes A's pins of that `surfaceId` and leaves B's unchanged.
  - `actions_test.dart`:
    - `upstream_e2e_outbound`: for each `upstream/e2e/*.yaml` with `expectOutbound`, after its `uiOps`, `sendUiMessage` receives messages equal to `expectOutbound`, timestamps excepted.
    - `home_button_sends_action`;
    - `inline_error_forwarded_home_error_not`;
    - `action_refusal_shown`.
  - `ui-feed.test.mjs` `ui_action_entry_shaped`: `userMessage` is shown when present, else `Action: <name>`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm test && npm run build && cd ../core && cargo test -p pidroid-core --features test-hooks --test actions`, then `cd ../ui && flutter test test/actions_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement it.** Regenerate frb.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js ui && git commit -m "feat: A2UI actions and renderer errors become turns through upstream's renderer-to-agent path"`.

### Task 17: Chat in Flutter: the conversation list, attachments in the composer and the composer fixes

> **As built:** share-in is deferred to after v1 (owner, 2026-11-28), so the `share:` route and `importAttachment("shared", …)` below were not built; only `chat:<id>` and the composer's attachments were.

**Files:**
- Create: `ui/lib/conversation/conversation_list_page.dart`, `ui/test/conversation_list_test.dart`, `ui/test/composer_test.dart`
- Modify: `ui/lib/shell.dart` (Chat: list ↔ conversation; the shell owns the composer's controller and pending attachments; routes `share:` and `chat:<id>`), `ui/lib/composer.dart`, `ui/lib/host.dart` (calls Task 11's Pigeon `pickAttachments`), `ui/app.rs` and `ui/api/mod.rs` (`submit` returns `UiSubmitResult`, which **replaces** the `UiSubmit` enum, P19), `ui/test/fake_gateway.dart`, `ui/lib/gateway/*.dart`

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

- **Widgets** (upstream-android-flutter.md §1.5–1.6): Material 3 only, no new package. The list uses `ListView.builder`, a `SearchBar` and `MenuAnchor` (or a bottom sheet) for Rename and Pin, plus a ~15-line relative-time helper with `intl`. The chips are `InputChip`s with `onDeleted`. The composer's state is lifted to the shell (a `TextEditingController` and a `ValueNotifier<List<StagedAttachment>>`).
- **List:** a search field that filters titles client-side, case-insensitively; rows show the title, the relative updated time and a pin icon; a long press opens **Rename** and **Pin**/**Unpin**; a **New conversation** FAB. In Chat, the conversation's app bar has a back arrow to the list and the title.
- **Composer:**
  - an attach button (`tooltip` `Attach`) and removable chips for staged files;
  - text and attachments are cleared only when `submit` returns. A thrown error puts them back unless something new was typed meanwhile; `Failed` shows the snackbar `The turn failed: <error>` and puts nothing back, so no duplicate (1c carry-over);
  - the controller lives in the shell, so text survives a visit to Settings (1c carry-over).
- **Titles are untrusted text** (F14, Task 10 review): the conversation title in the list rows and in Chat's app bar is runtime-reported, so it must not read as app chrome. Render it inside `AgentContentFrame` (or the same agent-text styling), as plain single-line text, never Markdown.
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
  - Nothing is pruned, so there is no patching of the generated text (G3); the upstream `## Examples` are cut from the catalog instructions.
  - *Cost: a UI turn spends one or more `read` calls first.*
- **1d-R2 (self-contained `render_ui`).** Every call creates its surfaces in full; the latest call per `surfaceId` is shown, and earlier rows say `Replaced below`. Equivalent to the spec's replay in transcript order when calls are self-contained. *Cost: an update resends the whole surface.*
- **1d-R3 (media through Rust; owner 2026-11-27).**
  - Nothing is pruned.
  - Media load only through Rust: fs grants for VFS paths, and egress for URLs (`net:` grants, SSRF filter). They are staged as cache files that Flutter plays or shows, and a refusal never prompts.
  - `openUrl` goes behind `device:intents.open` (G2).
  - *Cost: a video downloads in full (≤ 64 MiB) before it plays.*
- **1d-R4 (conversation list in a Durable session document; first-line titles; owner 2026-11-27).** Meta is display data from the runtime, kept in conversation-meta's session document; titles come from the first user line, not a model call. *Cost: plainer titles; a model-written title (through `api.models` in a hook) is a small follow-up. Before titles can come from the model, that follow-up applies the F10 rule (a title may not start with "PiDroid", as for agent notifications) and makes `clean_title` strip or cap combining marks (Mn) too (Task 10 review).*
- **1d-R5 (device minimal).** `share`, `intents.open` (any scheme, approved per URI, Task 15) and `notify.post` only; agent notifications have no action buttons; background starts become a notification the user taps. *Cost: agent-defined notification actions wait.*
- **1d-R6 (`/resources` mount, `fs:/resources:read` allow; owner-approved).**
  - One read-only mount holds the bundled docs, examples, skills and package sources (`.map` files excluded).
  - It is embedded as a gzip tar, because native libraries are stored uncompressed in the APK, and unpacked only when its digest changes.
  - Measured 2026-11-27: about 7.2 MB uncompressed; Task 4 records the APK delta and the unpack time here:
    - `dist/resources/`: 1,450 files, 7,548,891 bytes; `OUT_DIR/resources.tar.gz` 1,787,169 bytes (gzip level 9).
    - Release APK (x86_64 only, as `scripts/test.sh` builds it): 57,484,525 bytes at 7bde33f (built in a `git worktree`, E3), 59,427,013 bytes after: +1,942,488 bytes (`libpidroid_core.so` +1,942,488). The archive is embedded in each ABI's library, so a two-ABI APK grows about twice that (about 3.9 MB), under the 5 MB limit.
    - First-start unpack on the run.cloud emulator (API 36, x86_64; `scripts/emulator-selftest.sh core`): `resources_unpack_ms=71`.
  - *Cost: a larger APK and a one-off unpack after each update.*
- **1d-R7 (no model picker).** v1 has one configured model; the picker arrives with a second model (Phase 3 or the custom-provider follow-up). *Cost: spec §7.6's "visible model picker" waits.*
- **1d-R8 (height cap, not a label).** Agent boxes are capped at `min(560 dp, 60 %)` with inner scrolling, so a box's border is always on screen before actions are forwarded. *Cost: tall surfaces scroll inside their box.*
- **1d-R9 (`Intl`).** The en-US polyfill stays; FormatJS only on a concrete failure (owner, 2026-11-26). Task 5 records the audit counts here:
  - `npm run intl-audit` on `dist/agent.mjs` with the a2ui built-in installed (2026-11-27): every member 0 (no `Intl.*`, `toLocale*` or `localeCompare` call site outside the polyfill). The basic catalog's formatting functions (`formatNumber`, `formatCurrency`, `formatDate`, `pluralize`) run in the Flutter renderer, not in the runtime, and web_core's `basicCatalog` is not bundled (see 1d-R32). `cargo test -p pidroid-core --features test-hooks --test intl` passes; nothing was added to `intl-polyfill.ts`.
  - Bundle after Task 5: `dist/agent.mjs` 3,655,270 bytes (3,610,980 before: +44,290). Boot on the dev host (debug build, `agent_lifecycle` `boot_times_source_vs_bytecode`): median 1.31 s from bytecode, 1.55 s from source. This is a debug build on the dev host with no earlier baseline to compare; Task 18 records device numbers.
  - Task 18 (2026-11-28), run.cloud emulator (API 36 x86_64), `scripts/emulator-selftest.sh perf` twice: `dist/agent.mjs` 3,719,985 bytes at 93f4e63; boot median 722.0 / 726.1 ms from bytecode, 886.5 / 877.5 ms from source (1b on the same emulator: 375–385 ms and 523–527 ms; `docs/perf/2026-11-26-phase1b-boot.md`). Pixel numbers: owner checklist item 34.
  - Boot split (final fix wave, 2026-11-28; `docs/perf/2026-11-26-phase1b-boot.md`): those Task 18 boots each used a fresh data dir, so they include the first-start `/resources` unpack. Medians of two emulator runs: bytecode 683.7 / 682.2 ms = resources unpack 314.5 / 313.3 + module load and evaluation 356.0 / 355.3 + JS `boot` 9.2 / 9.6 + stores, spawn and the rest about 4.5 ms; with `/resources` pre-installed (an ordinary restart) **369.5 / 365.9 ms**, the 1b figure, still about 23 % over the 300 ms guideline (OD-18, the owner's). Module load and evaluation dominates (about 96 % of a restart); the follow-up is to find what the bundle's top level evaluates at load and defer it, and to see how much of the first-start unpack is its per-file fsync (`export::sync_tree`; 1d-R6's `resources_unpack_ms=71` is a quarter of the 315 ms seen inside `Agent::start`, not investigated). Not optimised in this wave.
  - `render_ui` parse (`compileUi`) on the emulator (suite `perf`, `render_ui_256k`): one `Text` holding a 256 KiB string 359 ms; a `Column` of `Text` components: 16 KiB (about 700 components) 352 ms, 64 KiB (about 2,800) 1,439 ms, 256 KiB (about 11,000) **over the 2 s CPU slice** (the runtime is poisoned and restarted). Parse time grows about linearly with the component count (about 22 ms per KiB of dense components), so `MAX_UI_INPUT` (256 KiB) does not keep a component-dense input inside the slice; any input whose wire output passes 65,280 bytes fails the details cap anyway. Owner decision: lower `MAX_UI_INPUT` (64 KiB keeps the emulator at about 1.4 s, little margin for slower phones; 32 KiB about 0.7 s), or leave it. **Decided (owner, 2026-11-28): `MAX_UI_INPUT` is 32 KiB**, with the same `UI too large: … bytes of input (at most 32768).` error; the probe is now `render_ui_32k` (16 and 32 KiB of components, and one 32 KiB `Text`), and Pixel item 34 times the 32 KiB dense input on a phone.
- **1d-R11 (`DateTimeInput` picker; owner-accepted).** The upstream picker dialogs show no agent text, only agent-chosen dates and a range; they cover the whole screen while open. *Cost: a surface can open a full-screen Material picker over trusted chrome; the user closes it.*
- **1d-R12 (opening URLs, G2; owner 2026-11-27).** `device:intents.open` covers both the `open_url` tool and surface `openUrl`.
  - Every URI scheme is allowed, and every open is approved on a card showing the exact URI.
  - Kotlin uses `ACTION_VIEW` only, with `FLAG_ACTIVITY_NEW_TASK`, and reports a clear no-app error.
  - One new grant target, `Target::Origin`, lets `1 hour`/`Always` cover an http(s) origin; other schemes' lasting grants are exact URIs.
  - A surface's ask is an ordinary pending approval under a synthetic `ui-open:<hex>` task id, answered on the usual channel and never delivered to the runtime.
  - *Cost: a small special case in the broker's grant minting; an app-specific scheme can open any app that claims it, after the user approves the exact URI.*
- **1d-R13 (instructions are the user's; F1).** They live in `<data>/config/instructions.md`, outside the VFS; the runtime reads them through a read-only host function. *Cost: the agent cannot edit them on request; the user does it in Settings.*
- **1d-R14 (routes; F9 option a).** `chat:<id>` joins `inbox` as an intent route; it only selects a conversation. *Cost: any app can switch PiDroid's open conversation (harmless).*
- **1d-R15 (runtime-reported text in chrome; F5, F14).** Conversation titles and the `RunFailed` notice's conversation id come from the runtime; Rust strips or validates them and Flutter shows them as plain text. *Cost: odd characters vanish from titles.*
- **1d-R16 (accepted residuals).**
  - A URL query can carry data to an always-granted origin; this is inherent to `net:` grants.
  - A slow built-in can still trip the CPU slice on input past the F15 bounds and rerun until `restart_limit` (HTML conversion no longer can: it runs in a separate process under `CONVERT_TIMEOUT`, Task 8b).
  - *Cost: as stated; all inside spec §7.3's "no per-extension enforcement".*
- **1d-R10 (stamp key).** The `{ext, ver}` stamp lives in `details._pidroid`. *Cost: a tool's own `_pidroid` key would be overwritten (none exist).*

- **1d-R17 (`render_ui` validates once).** `parseResponse` only, with no second `validatePayload`: it returns validated messages and throws when a renderer would reject one (`node_modules/@a2ui/agent/README.md`, "Getting started" and "Chat and canvas"). `validatePayload` stays for tool views at build time. *Cost: none; one check fewer.*
- **1d-R18 (upstream conformance data).** These replace the hand-written fixtures:
  - the 43 v1.0 basic-catalog examples;
  - the e2e Express scenarios;
  - `markdown_subset.yaml`;
  - the data-model YAML, which `apply_pointer` uses as vectors.

  They are vendored from the a2ui repository at the release commit (`a2ui/catalogs/basic/v1/examples/`, `a2ui/conformance/{e2e,adapter,core}/`). Only PiDroid-override fixtures remain hand-written. The JS and Dart A2UI packages move together, pinned by a test. *Cost: one vendored directory to refresh on upgrade.*
- **1d-R19 (actions on upstream's path).**
  - **Dart:** `MessageProcessor(unifiedOutbound: true)` sends whole `ActionMessage`/`ErrorMessage`s.
  - **Runtime:** `RendererToAgentMessageProcessor` handles them, and the turn content follows upstream's `{"a2ui":{"messages":[…]}}` (`a2ui/docs/.../guides/agent-integration.mdx` Step 4).
  - **Feed:** `userMessage` is shown.
  - **Errors:** renderer errors return to the model, at most 2 in a row (`a2ui_flutter` `example/lib/chat_session.dart`, `maxErrorTurns`).
  - **Kept:** Rust's caps and F12's data framing.
  - *Cost: action turns are larger than the old one-line text.*
- **1d-R20 (Retry from `runFailure`).**
  - Retry reads `pi.live.runFailure` and submits `{type: "continue"}` (pi-durable README "Failures and Recovery"; `test/examples/33-turn-limit-and-continue.ts`).
  - `afterFailedRun` is set explicitly to `"keep"`.
  - Notices are deduped by `runFailure.taskId`. The plan's old `pi.run` kind did not exist; runs report as `pi.generation`.
  - *Cost: none.*
- **1d-R21 (conversations on Durable's hooks).**
  - Rows are registered in `conversationCreated`, skipping task-owned conversations; titles are set with `admit` in the same commit; the list is pushed from `watchDoc` (pi-durable `dist/harness/types.d.ts` L746, L130; `dist/types.d.ts` L1061; `test/examples/34-submit-in-commit.ts`).
  - "Parked" is decided from the conversation's own `pi.live` slots.
  - *Cost: none.*
- **1d-R22 (stamping in `afterTool`).** A last-installed hook stamps results the Harness writes itself (gate blocks, invalid arguments, interruptions; pi-durable README "Hooks"). *Cost: one tiny extension.*
- **1d-R23 (fs-search text verbatim).** Descriptions, defaults and the basename glob rule are copied from pi-coding-agent 1.6.1 `dist/core/tools/{grep,find,ls}.js`. The implementation stays ours, because upstream spawns `rg`/`fd`. *Cost: none.*
- **1d-R24 (upstream examples in `/resources`; owner 2026-11-27).** All of Pi Durable's MIT `test/examples` ship as-is from the pinned 1.6.1 commit, with their license, vendored by a pinned, checksummed fetch script. A single doc sentence says that some use Node APIs. One PiDroid example remains. *Cost: some examples show Node-only APIs the agent must replace.*
- **1d-R25 (images through `images/fit`).**
  - Attachments use `fitImage` and `imageLimits`; `read` gets `createReadTool({images})`, and every tool result gets `createFitImagesExtension`. All go through a host-backed `ImageProcessor` (Rust `image` crate), because Photon needs WebAssembly (pi-durable README "Tools"; `test/examples/47-fit-images.ts`).
  - Kotlin only stages bytes, converting only HEIF/AVIF.
  - *Cost: one Rust dependency; HEIF needs Kotlin's decoder.*
- **1d-R26 (Android notification and share details).** Each item follows developer.android.com ("Notification channels", "Send simple data", "FileProvider risks") and androidx.core:
  - agent notifications get their own channel, `agent_messages`;
  - every content `PendingIntent` gets `setIdentifier`;
  - share-out uses `ShareCompat.IntentBuilder`;
  - notifications use `NotificationCompat`, including `setSilent`;
  - `androidx.core` is pinned at 1.19.1.

  *Cost: none.*
- **1d-R27 (media URLs per the spec).**
  - The spec's media URL rules apply ("render nothing" otherwise).
  - `data:` URLs are supported through Rust's sniffing at 16 MiB.
  - `Image` copies upstream's `variant`/`fit` layout (`basic_catalog_implementation_guide.md`, "Media URLs"; `a2ui_flutter` `image.dart`).
  - *Cost: a small copied layout.*
- **1d-R28 (`openUrl` callback; owner 2026-11-27).**
  - It relies on a2ui_core's activation and scheme checks and refuses nothing itself: all schemes go to the approval card.
  - This knowingly relaxes the spec's http/https-only `openUrl` rule (`basic_catalog_implementation_guide.md`).
  - *Cost: a surface can ask to open `mailto:` or `tel:` links (never dial directly: `ACTION_VIEW` only), and the user approves each one.*
- **1d-R29 (Kotlin for share-in, pickers and URL opening; share-in itself deferred to after v1, owner 2026-11-28).** These stay in Kotlin, not in `share_plus`, `receive_sharing_intent` (lesser-known), `image_picker`, `file_picker` or `url_launcher`.
  - They are Rust-authorized and usable from the background.
  - They enforce F2 and F3.
  - One path serves both tools and surfaces (upstream-android-flutter.md §1.1–1.3).
  - Attachment staging (share-in's too, when it returns) uses generated file names ("Dirty Stream"); `MainActivity` opts into `intentMatchingFlags="enforceIntentFilter"`.
  - *Cost: our own ~200 lines of Kotlin.*
- **1d-R30 (`video_player` with a copied `MediaPlayer`).** a2ui_flutter's player accepts only http(s) URLs and is not exported (`lib/src/catalog/basic/media.dart` L76–83), so PiDroid keeps a copy that takes a staged file. An upstream request for a source hook is filed. *Cost: about 170 copied lines until upstream adds the hook.*
- **1d-R31 (Pigeon for the host channel).** When Task 11 adds methods, the 1c hand-written `MethodChannel` (1c-R18) gives way to `pigeon` 30.0.4, which generates type-safe Dart and Kotlin. Its output is committed and checked for staleness. *Cost: one dev dependency and generated files.*
- **1d-R32 (`render_ui`'s catalog at runtime; Task 5).**
  - The runtime loads the catalog from its JSON document (`dist/a2ui-catalog.json`, written from `pidroidCatalog()`), with upstream's `InMemoryCatalogProvider` (the SDK's "Loading catalogs"), in `builtins/a2ui/compile.ts`, which holds `compileUi`. `pidroidCatalog()` itself stays build-time only: web_core's `basicCatalog` carries its Lit renderers, whose classes extend `HTMLElement` at load, and QuickJS has no DOM. A test checks that both catalogs have the same id and generate the same skills.
  - Upstream e2e turns that update a surface an earlier turn created (`surface(…, update=true)`) are rejected by `compileUi` (`Surface not found`), since each call is self-contained (1d-R2, F18); the tests assert that. Three first turns compile to their `expectWire`.
  - The example round trip compares against each example flattened as upstream's own specification round trip does (one `createSurface` with the components reachable from `root` and the final data model; `python/a2ui_agent/tests/test_specification_roundtrip.py`): the Express compiler emits that inline form, never the split `createSurface`/`updateComponents`/`updateDataModel` messages, so the raw messages cannot round-trip exactly. All 43 deep-equal.
  - Upstream's `parseResponse` recovers a missing closing tag at the end of the answer and a missing opening tag (text before the block included); that recovery is accepted, since the recovered block is checked like any other (`a2ui.test.mjs` `unclosed_block`). `render_ui` refuses a `ui` over 32 KiB (`MAX_UI_INPUT`, owner 2026-11-28; it was 256 KiB, see 1d-R9) before parsing, and cuts an error text to its first 2 KiB plus ` […]`, since upstream errors can quote the input.
  - *Cost: one more file; the runtime reads the catalog through its document, which the Flutter test already pins.*
- **1d-R33 (Task 18 emulator UI test; 2026-11-28).**
  - `home_action_starts_turn` expects `Action: sign_in`, not `Action: save`: the brief's fixture, `anthropic_render_ui.sse`, is upstream's `login_form_action`, whose button sends `sign_in`, and the Rust and JS tests pin it.
  - The mock scripts a turn when the request's *last* message is a user message holding the marker and no `tool_result` (Durable continues a thread, so a later request carries only its new message), and gives each scripted reply its own call id (`toolu_s<n>`): the fixtures all say `toolu_1`, and at Task 18 a second `toolu_1` in one conversation did not show as its own row (fixed in the final fix wave: tool items are keyed by assistant entry and call id, 1d-R34).
  - Share-in is deferred to after v1 (owner): the brief's share-in checklist line is dropped; the Pixel checklist has a composer-attachment line instead, with the HEIC check.
  - *Cost: none.*

- **1d-R34 (final fix wave, 2026-11-28).**
  - **Repeated tool-call ids.** pi-ai's openai-completions writes `id: toolCall.id || ""` (`dist/api/openai-completions.js`, 1.6.1 and 1.7.0), so call ids can repeat across turns; pi-durable keys tool tasks per assistant entry (`harness/generation.js` `createToolTask(tx, runtime, assistant, callId, …)`) and takes the first call of a repeated id within one entry (`readCalls`). Feed items are keyed `tool:<assistant entry id>:<call id>` (also the tool view's surface key), each result joins the nearest earlier call with its id, `render_ui` surfaces belong to item keys, and `image-budget` scopes a result's path to that call. *Cost: tool view surface keys are up to 278 bytes.*
  - **Renderer errors name the render by its result entry (last batch, 2026-11-28).** A surface error carries `renderId`, the entry id of the `render_ui` result that drew the surface (Rust `UiToolCall.result_id`, checked by `valid_entry_id`), not the call id: with repeated or empty call ids, "each render reports once, only the newest" compared the wrong thing. Dart `InlineSurface.renderId` → Rust `UiRendererMessage.render_id` → JS `submitUiMessage(…, renderId)`, `latestRenderOf` (returns the result's `String(entry.id)`) and `errorTurnAllowed`; the stored `pidroid.ui-error` data holds `renderId` (no compatibility: pre-release). Tests: `actions.rs` `reused_call_id_reports_the_redraw` (two renders under the call id `""`: the redraw's error reports, the first is stale), `a2ui.test.mjs` `latest_render_of`, `inline_surface_test.dart` `reused_call_id_same_surface_newer_wins`.
  - **Conversation list cap (known limit).** The runtime pushes at most 500 conversation rows (Caps). Older conversations drop from the list: they cannot be opened from the UI, and a failed run in one gets no `RunFailed` notice. *Cost: a heavy user loses access to old conversations until the list pages (a follow-up).*
  - **Phase 2 entry condition: media downloads.** Surface media downloads (Task 15) use the runtime's egress body table, so JS could read or abort a Home media download by its id. Before untrusted extensions load, media downloads need a table of their own (or ids JS cannot name).
  - **Phase 2 entry condition: fs notice grants are mount-wide** (`Target::Any`, e.g. `/shared` from a surface `Image`; recorded at Task 15): narrow them before untrusted extensions load. `device:intents.open` and `device:share` are never granted from a notice, and `validate_spec` refuses a capability-wide allow of them (CLI `grants set`, restore).
  - *Cost: as listed.*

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
- **Phase 4 (release readiness):**
  - Before a Play release, `USE_EXACT_ALARM` will likely fail Play policy for an agent. Plan the `SCHEDULE_EXACT_ALARM` path:
    - check `canScheduleExactAlarms()`;
    - send the user to `ACTION_REQUEST_SCHEDULE_EXACT_ALARM`;
    - handle `ACTION_SCHEDULE_EXACT_ALARM_PERMISSION_STATE_CHANGED`;
    - fall back to `setAndAllowWhileIdle` when it is denied (developer.android.com, "Schedule alarms"; upstream-android-flutter.md §2.2).
  - Consider `ELAPSED_REALTIME_WAKEUP`.
- **Direct media streaming** (owner discussion): a Media3 `DataSource` backed by Rust over JNI would stream through egress with grants and SSRF checks (upstream-android-flutter.md §1.4).
- **Follow-ups:** model-written conversation titles (an `afterRun` hook using `api.models`, pi-documented); agent notification actions; a model picker; Express if spike 3.3 favours it.

