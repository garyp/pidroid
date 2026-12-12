# PiDroid v2 Phase 2a (Extension Loader and Install) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Close every Phase 1 entry condition, then let the agent write a standard Pi Durable extension on the device, let the user review and install it on a trusted card, and load it without a rebuild, with versions, pins, enable/disable and rollback.

**Architecture:**

- **Rust owns the whole install path.**
  1. The draft under `/workspace/ext-drafts/<name>` is snapshotted, hashed and staged outside the VFS.
  2. A trusted Inbox card shows its manifest, capability diff and source diff.
  3. Install copies exactly that snapshot to `/extensions/<name>/<version>` and records its SHA-256 pin in `policy.db`.
- **Loading.**
  - TypeScript is transpiled in Rust with `oxc` (types stripped only) and cached by content hash.
  - A Rust module loader (rquickjs `Resolver` + `Loader`) resolves each extension's relative imports inside its own version directory.
  - An import map points bare specifiers at the agent bundle's own module instances, following pi-coding-agent's `VIRTUAL_MODULES` pattern.
  - Each extension gets its own `pidroid:*` instance, named by Rust.
  - A bundle export, `installExtension`, installs the extension's `defineExtension` into Durable's registry with the 1d stamp and its manifest's capability declarations.
- **Rust stays the only boundary (OD-13).** Leases and extension names are minted or chosen by Rust, and raw host functions are out of extension code's reach. A hostile extension in the shared heap can still subvert both, which the spec accepts (§7.3 "What is given up").

**Tech Stack:**

- Rust 1.97.0 core (1a–1d), with new crates `oxc` and `similar` (Global Constraints);
- rquickjs 0.14.0's existing `loader` feature;
- runtime-js on Pi Durable, pi-ai and chord 1.6.1, and `@a2ui/agent` 0.2.1;
- Flutter 3.50.1 and frb 2.13.0.

**Spec:** [`docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`](../specs/2026-11-24-pidroid-v2-architecture-design.md). Read §6.3 (module loader), §7.2 (on-device TypeScript, startup), §7.3 (boundary, approvals, core-only actions), §7.6 (tool views, version stamp), §7.7, §7.10, §9 and §11 Phase 2.

**Inputs:**

- [Phase 2 overview](2026-11-28-pidroid-v2-phase2-overview.md) (the split; this plan is 2a).
- Plans 1a–1d and their rulings. The Phase 2 entry conditions are in 1a rulings "Phase 2 entry condition", 1b rulings "Phase 2 entry conditions (cumulative)", and 1d rulings T1, `pidroidCall`, `grant_from_notice`, fs notice grants and 1d-R34 media.
- The capability exploration (owner deferred a redesign: reuse the 1a broker; exploration §4.6, §7.4).
- `CLAUDE.md`: check upstream first, the dependency policy, and no migration code.

## Upstream cross-check (2026-11-28)

Versions checked on npm and crates.io today. Sources are in the session scratchpad `upstream/` (`v161`, `v170`, `v170dl`, `oxc`).

| Area | Checked | Finding | Used in |
|---|---|---|---|
| Pi Durable | 1.6.1 (pinned) vs **1.7.0** (2026-11-27) | `CHANGELOG.md` 1.7.0 has no entries. The `dist/` diff is one line: `harness/usage.js` sums `imageOutput`. `Registry.install` replaces an installed extension of the same name in place, and `uninstall` removes it by name (`dist/harness/types.d.ts` L476–481, 1.6.1 = 1.7.0). README "Extensions": "Nothing in the registry is stored; conversations store extension names", and a missing definition blocks a task until installed. | Tasks 7, 8 (hot load and rollback by `install`/`uninstall`; no upgrade needed in 2a, see Owner questions) |
| pi-coding-agent | 1.7.0 | `dist/core/extensions/virtual-modules.js`: extensions resolve `@earendil-works/*` and `typebox` to the host's bundled module namespaces (`VIRTUAL_MODULES`), never to their own copies. Its `loader.js` loads with jiti, which needs Node. | Task 7: the same map, with Rust resolving it; jiti is not usable on QuickJS |
| pi-codemode | 1.7.0 (identical `dist/` to 1.6.1) | `RemoteCodemodeSandbox` with a plain-data VM protocol (`dist/runtime/remote.d.ts`, `protocol.d.ts`) | Overview 2c only |
| pi-mcp | 1.7.0 | `McpClient`, `StreamableHttpTransport` (MCP 2025-11-25, injectable `fetch`) | Overview 2e only |
| oxc | **0.158.0** (newest at least two weeks old; 0.160.0 is from 2026-11-23) | `oxc_transformer/examples/transformer.rs`: `Parser` → `SemanticBuilder::build` → `Transformer::new(&alloc, path, &TransformOptions::from_target("esnext")).build_with_scoping(scoping, &mut program)` → `Codegen`. `from_target("esnext")` lowers nothing, so only TypeScript is stripped. | Task 5 |
| rquickjs | 0.14.0 (pinned; 0.15.0 is from 2026-11-27) | `loader.rs`: `Resolver::resolve(ctx, base, name, attributes)` sees the importing module's name, and `Loader::load(ctx, name, attributes)` returns a declared module; `AsyncRuntime::set_loader`. QuickJS reuses a module already loaded under a name (the bundle, `agent`). | Task 7 |
| similar | 3.2.1 (2026-10-24) | `TextDiff::from_lines(...).unified_diff()` | Task 8 (source diff) |
| PiDroid's own provisional format | `runtime-js/agent-docs/docs/extensions.md` "Declaring capabilities", `examples/extensions/ask-before-sharing.ts` | 1d ruling: Phase 2 implements the format or updates both | Tasks 5, 10 (made final, with two derivation rules) |

What upstream has no equivalent for, so PiDroid builds it:
- the snapshot, pin and trusted install card (spec §7.10; pi-coding-agent's "project trust" trusts a directory, not a reviewed snapshot);
- the Rust resolver (QuickJS has no Node resolution);
- the capability declarations (PiDroid's broker).

## Scope decisions (made while writing this plan)

- **Built-ins stay bundled.** They keep the build-time `pidroid:*` plugin and precompiled bytecode (Home within 1 s, spec §4), and their tool views stay in `dist/tool-views.json`. 1d's note that "the loader takes over `build.mjs`'s per-extension binding" is narrowed: the loader serves installed extensions, with the same `bind(ext)` shape.
- **Install sources: agent drafts only.** The only install source in 2a is `/workspace/ext-drafts/<name>` through `propose_extension` (spec §7.10 step 1). Installing from a folder the user picked is an owner question.
- **No tests in 2a.** `pidroid.test` is required and must name a file of the snapshot (spec §7.7: required), but it runs only from plan 2b. The card says **"Tests: not run"**.
- **Proposals do not park the tool.** `propose_extension` returns once the card exists; the user answers in the Inbox whenever they like.
- **Versions are immutable.** A proposal whose `version` is already installed under that name is refused. Rollback means enabling another kept version. Nothing is deleted in 2a.
- **Old module code stays in memory.** QuickJS cannot unload modules: after an update or a rollback the old version's modules stay loaded but uninstalled, until the next runtime restart. Running calls finish on the old code (spec §7.7, "Hot reload").
- **`pidroid.capabilities` format is final** (1d provisional format, two additions, Task 5): `fs` may omit `mount` (derived from `path`), and `net` may omit `origin` (derived from `url`).

## Global Constraints

### Carried (still binding)

- **The Global Constraints of plans 1a–1d apply unchanged**, among them:
  - exact pins;
  - build Rust from `core/` (`cargo test -p pidroid-core` without hooks, never `--workspace` for that step);
  - no real API keys in tests (`test-key` against loopback mocks);
  - runcloud CLI only on API 36;
  - frb API without data enums or `u64`;
  - agent content inside `AgentContentFrame`;
  - trusted UI rules: reserved styling for cards the user decides on, and runtime-influenced text rendered as untrusted plain text.
- **No migration code** (CLAUDE.md). `policy.db` goes to **version 4** (Task 6). Any other version is refused with the existing "delete the data directory" error.
- **Dependencies follow CLAUDE.md**:

  | Dependency | Version | Use |
  |---|---|---|
  | `oxc` (Rust) | `=0.158.0`, `default-features = false`, features `transformer`, `codegen`, `semantic` | strip TypeScript (Task 5) |
  | `similar` (Rust) | `=3.2.1` | unified source diffs for the card (Task 8) |

  Both are widely used (crates.io downloads: oxc ~2.5 M, similar ~266 M).
- **Keep it simple; no permission redesign** (O8). No new capability. Install, enable, disable and rollback are core-only, trusted-UI actions (spec §7.3), and they are audited.

### Extension rules (spec §7.7, OD-23)

- **Name:** `^[a-z0-9-]{1,64}$`. It is not a built-in name (`BUILTIN_EXTENSIONS`, written by `build.mjs` to `dist/builtins.json` and embedded) and not `extension-install`.
- **Version:** `^[0-9A-Za-z.+-]{1,32}$`. It is compared as a string; it is not semver-checked.
- **`package.json`:**
  - required: `name` and `version`, plus `pidroid.extensions` (1–8 relative entry paths, each `.ts` or `.js`) and `pidroid.test` (a relative path);
  - optional: `pidroid.capabilities` and `pidroid.toolViews` (1d shape); optional and ignored: `description` (cut to 300 chars on the card), `type`, `exports` and `dependencies`.

  Any other key under `pidroid` is refused, and so is a `pi` key that has `extensions`.
- **Each entry** exports exactly one `defineExtension` whose `name` is the package name.
- **Tool names** must not equal a built-in's tool or another enabled extension's tool (Review Focus 4).
- **Draft snapshot caps:**
  - ≤ 128 files, each ≤ 512 KiB, ≤ 2 MiB in total;
  - path segments `^[A-Za-z0-9._-]{1,64}$`, depth ≤ 6, no `..`;
  - regular files only (symlinks refused);
  - file types `.ts .js .mjs .json .md .txt`;
  - UTF-8 text.

  A snapshot that breaks a cap is refused, and the error names the file and the cap.
- **Digest:** SHA-256 over the files sorted by path, each as `path \0 len(u64 BE) bytes`. The card shows its first 12 hex digits.
- **Pending proposals:** at most 8. A new proposal for a name replaces that name's pending one.

### Capability declarations (final format; replaces the 1d "provisional" note)

- **Shape.** `pidroid.capabilities` is `{ "<tool>": [ <request>, … ] }`, where each request is a `CapabilityRequest` (`core/schema/capabilities.schema.json`).
- **Placeholders.** A string value that is exactly `"{args.<key>}"` (key `^[A-Za-z0-9_]{1,64}$`) is replaced by that top-level string argument of the call. A device request's top-level `args` values may use placeholders too. Placeholders are refused in `kind`, `mount`, `op` and device `op`.
- **Derived fields:**
  - `fs`: `path` is resolved like the upstream tools (`resolveToolPath(path, cwd)`). Without `mount`, the mount is derived from the path (`fsRequest`).
  - `net`: `url` is normalized with `new URL(u).href` and must be http(s). Without `origin`, the origin is `URL.origin`.
- **Unfillable requests are dropped.** A missing or non-string argument, a non-http(s) URL, or a path outside every mount drops that request. The call then runs undeclared, and Rust refuses its host call with `CapabilityRequired` (spec §7.3 step 7, fail closed).
- **Keys** must be tools the extension defines (checked by `installExtension`).

### Lease and identity binding (entry conditions; Tasks 1, 7)

- **Leases.** On `allow`, `broker_check` returns `{verdict: "allow", lease: <32 lowercase hex, getrandom>}`.
  - Rust keeps `token → task id` in memory, ended by `cancel_task` and dropped with the process.
  - Host calls carry `call: <token>`. A task id given as `call` matches nothing.
- **Fetch.** The `fetch` shim ignores `pidroidCall`. It takes `init.pidroidContext` (a chord `Context`) and asks the bundle's call lookup, which the bundle registers once at load, for the token.
- **Raw host functions.** The bundle captures `globalThis.__host` at load, then deletes it. Rust checks after the bundle loads that `typeof globalThis.__host === "undefined"`, and fails the start otherwise.
- **Extension names.** Rust writes each extension's `pidroid:*` instance with the name from the verified manifest. Every host function that takes `ext` refuses a name that is neither a built-in nor an installed extension (`BadHandle: unknown extension <x>`).
- **Residual (accepted, OD-13, OD-14, spec §7.3 "What is given up").** Extension code shares the heap. One that patches shared intrinsics (`WeakMap.prototype`, `JSON`) can read tokens or rewrite names. Attribution stays advisory, and a lease still covers only the exact parameters the user approved, for one call, for at most 10 minutes. See Owner questions (intrinsics freezing).

### Caps and values (proposal)

| What | Value |
|---|---|
| Continuous background awake time (`active`, no UI attached) | `AWAKE_CAP_MS` = 60 min; then background work is paused (as after a user Stop) with notice `AwakePaused` |
| Failed resumes in a row before the active wake is dropped | `MAX_FAILED_RESUMES` = 3; then `WakeState {active: false, at: now + 1 h}` |
| Card source diff | ≤ 3,000 lines in total, each line cut to 300 chars; the rest is `… N more lines` |
| Extension module load slice | the normal `cpu_slice` (2 s), not the trusted 20 s |
| Transpile cache | `<data>/cache/ext-js/<sha256(oxc version + path + source)>.js`, not exported, deleted freely |

### Data directory additions

```text
<data>/db/policy.db                     version 4: tables `extensions`, `ext_proposals` (Task 6)
<data>/ext-staging/<proposal id>/       snapshot files, outside the VFS, not exported (Task 6)
<data>/vfs/extensions/<name>/<version>/ installed snapshots, exported (already in 1a export)
<data>/cache/ext-js/                    transpile cache (Task 5)
```

### Notices added (copy, exact)

| Kind | Title | Body |
|---|---|---|
| `ExtensionFailed` | `An extension was turned off` | `<name> <version>: <reason>`. Reasons: `it failed to load: <error, first 300 chars>`, `it used too much time or memory while loading`, `its files no longer match what you installed` |
| `AwakePaused` | `Background work paused` | `PiDroid worked in the background for an hour without a break. Open the app to let it continue.` |

## Review Focus

1. **The agent keeps editing the draft after proposing it.** The installed files are exactly the snapshot on the card, never the newer draft. *Task 8: `install_uses_the_snapshot_not_the_draft`.*
2. **An extension hangs or allocates without bound at load** (`while (true) {}` or a huge array at top level). The runtime restarts once and that version is turned off with `ExtensionFailed`. Other extensions, conversations and Home keep working, and the next start does not loop. *Task 7: `hanging_extension_load_is_turned_off`, `heap_bomb_load_is_turned_off`.*
3. **An extension imports what it must not:**
   - a path out of its directory (`../../other/1.0.0/x.ts`);
   - the bundle (`agent`), or an instance of another extension (`pidroid:device@other`);
   - a Node built-in (`fs`), or an unmapped package.

   The load fails with an error naming the import. Nothing is installed, and the previous version, if any, stays. *Task 7: `resolver_refuses_escapes_and_unknown_imports`.*
4. **An extension defines a tool a built-in or another extension already has** (`write`, `web_fetch`). The load is refused with `tool "<t>" is already provided by <owner>`, and the built-in tool is unchanged. *Task 7: `tool_name_collision_refused`.*
5. **An update whose new version fails to load.** The old version keeps running and stays enabled, and the new one is installed but off, with its error in Settings and an `ExtensionFailed` notice. *Task 8: `failed_update_keeps_the_old_version`.*

---

## File structure

**`core/pidroid-core/src/ext/`** (new):

| Path | Contents |
|---|---|
| `mod.rs` | `ExtensionStore` (policy tables, staging, install copy, activate), `ExtensionVersion`, `ExtError` |
| `manifest.rs` | `Manifest`, `DeclaredRequest`, `parse_manifest` |
| `snapshot.rs` | `Snapshot`, `read_draft`, `digest`, `write_to`, `read_installed` |
| `transpile.rs` | `transpile`, `TranspileCache` |
| `loader.rs` | `ExtModules` (the `ModuleSource` for installed extensions and the import map) |
| `proposal.rs` | `propose`, `ProposalCard`, capability and source diffs |

**Changed in core:**
- `runtime/{mod,quickjs,actor}.rs`: the `ModuleSource` hook.
- `broker/{mod,approvals,grants}.rs`: lease tokens, narrowed notice grants.
- `policy/{schema,mod}.rs`: version 4 and the new notices.
- `agent.rs`: loading at start, hot load, host fns `ext_propose` and the `ext` check.
- `egress/mod.rs`, `media.rs`: the private body table.
- `vfs/{readers,shared}.rs`: memory reservations.
- `app.rs`, `waker.rs`: the awake cap and failed resumes.
- `ui/{app,inbox}.rs`, `ui/api/{mod,types}.rs`.

**runtime-js:**
- `src/extensions.ts` (new: `installExtension`, `uninstallExtension`, `fillRequests`);
- `src/approvals.ts`, `src/host.ts`, `src/entry.ts`, `src/harness-adapter.ts`;
- `src/builtins/extension-install/{index.ts,package.json}` (new);
- `src/builtins/web-fetch/index.ts`, `build.mjs`;
- `agent-docs/docs/extensions.md`, `agent-docs/examples/extensions/ask-before-sharing/` (Task 10).

**Shims:** `core/pidroid-core/src/shims/globals.js` (fetch `pidroidContext`).

**ui/lib:** `inbox/inbox_page.dart`, `trusted/extension_card.dart` (new), `settings/extensions_page.dart` (new), `settings/settings_page.dart`, `conversation/conversation_page.dart`, `gateway/*.dart`.

---

### Task 0: A hidden root; attachments belong to their conversation and are in backups

Owner decisions (2026-11-28):
- **Root is a hidden system conversation.** Durable's root (id 1) holds no messages and never appears in the list.
  The first real conversation is created automatically as conversation 2 (at first boot, and whenever no listed
  conversation remains); every visible conversation is a created one. Nothing is ever submitted to root.
- **Attachments are associated with their conversation**, kept while it exists, and part of backups.
- **Delete conversation is deferred** until upstream Pi Durable ships real deletion — earendil-works/pi#11026 (open,
  in progress) and PR #12562 (`Harness.deleteConversations(ids)`, refuses root/owned/forks, opt-in `secureDelete` for
  SQLite; StoreStorage in #12582). When it is released: adopt it, implement whatever Storage support it needs in the
  Rust SQLite facade, turn secure delete on, and delete the conversation's attachments, pins and surfaces with it.
  No hide-only delete in the meantime.

**Files:**
- Modify: `runtime-js/src/harness-adapter.ts` and the conversation-meta built-in (root excluded from the list and from
  selection; create conversation 2 when none is listed; submissions never target root), `core/pidroid-core/src/agent.rs`
  / `ui/app.rs` (fallbacks: kept selection → newest listed → create one; never root), `ui/attachments.rs` (import into
  `/inbox/attachments/<conversationId>/<stamp>/<name>`; `check_attachments` requires the submitting conversation's own
  directory, checked against the same conversation the submit targets — preflight P1), `ui/app.rs` (`import_attachment`
  takes the conversation), `export.rs` (include `vfs/inbox` — restore already swaps it — with the same entry rules as
  `/files`; export `FORMAT` 2, older bundles refused — preflight P3), `runtime-js/src/builtins/attachments` and
  `image-budget.ts` (path shape), docs (plan 1d layout line, agent docs).
- Test: `tests/conversations.rs`, `tests/attachments.rs`, `tests/export.rs`, `runtime-js/test/*`

**Interfaces:**
- Produces: attachment paths `/inbox/attachments/<conversationId>/<stamp>/<name>`; root id `1` never listed,
  selected or submitted to; the first listed conversation is `2` on a fresh data dir.

- [ ] **Step 1: Write the failing tests.**
  - `root_is_hidden`: a fresh data dir lists exactly one conversation, id `2`, selected; `open_conversation("1")` and a
    submit to `1` are refused; after a restart the selection is `2`.
  - `last_conversation_replaced`: (via a test hook that drops rows) when no conversation is listed, boot creates a new
    one and selects it, never root.
  - `attachments_live_under_their_conversation`: an import for conversation 7 lands under `/inbox/attachments/7/`;
    submitting it from conversation 8 is refused `Invalid`.
  - `export_includes_inbox`: an export then restore round-trips `/inbox/attachments/7/...` byte for byte, and an image
    reference in conversation 7 re-fits after the restore; a FORMAT 1 bundle is refused.
- [ ] **Step 2: Run them and confirm they fail.** Run `cargo test -p pidroid-core --features test-hooks --test conversations --test attachments --test export`. Expected: FAIL.
- [ ] **Step 3: Implement it.** No migration (CLAUDE.md): refuse a data dir whose conversation list contains root
  with a "delete the data directory" error.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Stage the changed paths explicitly (preflight P23) and commit `feat: hidden root conversation; attachments per conversation; inbox in backups`.

### Task 1: Leases named by Rust-minted tokens; fetch named by context; raw host functions out of reach

Closes the entry conditions "Rust binds tool-call/task leases" (1a) and "the fetch `pidroidCall` key" (1d).

**Files:**
- Modify:
  - core: `broker/approvals.rs` (gate's allow mints a token; `cancel_task` drops it), `broker/mod.rs` (`authorize` resolves `call` as a token), `agent.rs` (start checks `__host` is gone);
  - shims: `shims/globals.js` (fetch);
  - runtime-js: `src/host.ts` (capture and delete), `src/approvals.ts` (`bindCall(context, token)`, `registerCallLookup`), `src/builtins/approvals/index.ts`, `src/builtins/web-fetch/index.ts` (`pidroidContext: context`).
- Test: `tests/common/mod.rs` (`lease` returns the token), `tests/broker.rs`, `tests/egress.rs`, `tests/approvals.rs`, `tests/web_fetch.rs`, `tests/shims.rs`

**Interfaces:**
- Consumes: `Broker::gate`, `Broker::cancel_task`, `Leases::OfCall` (1a O9).
- Produces:

```rust
// broker/approvals.rs
pub enum GateVerdict { Allow { lease: String }, /* other variants unchanged */ }
impl Broker {
    /// The task a live lease token names; None for an unknown or ended token.
    pub(crate) fn lease_task(&self, token: &str) -> Option<String>;
}
// authorize(req, ext, call): `call` is a token; resolved by lease_task, then Leases::OfCall(task)
```

```ts
// src/approvals.ts
export function bindCall(context: Context, lease: string): void;
export function callOf(context: Context): string | undefined;   // the lease token
// src/host.ts: `const HOST = globalThis.__host; delete globalThis.__host;` at module load
// shims: globalThis.__pidroidSetCallLookup(fn: (ctx: object) => string | undefined), callable once, then deleted
```

- [ ] **Step 1: Write the failing tests.**
  - `broker.rs`:
    - `lease_token_is_unguessable_and_task_ids_match_nothing`: after `lease(agent, "t1", req)` returns token `k` (32 hex), `authorize(…, Some(&k))` succeeds and `authorize(…, Some("t1"))` is `Err(Required)`.
    - `lease_token_ends_with_task`: after `cancel_task("t1")`, `authorize(…, Some(&k))` is `Err(Required)` and `lease_task(&k)` is `None`.
  - `egress.rs` `fetch_lease_needs_the_token`: `fetch_open {call: "t1"}` is refused with `CapabilityRequired:`, and `{call: k}` completes.
  - `shims.rs`:
    - `pidroid_call_key_is_ignored`: a probe `fetch(url, {pidroidCall: k})` sends no `call` (the recorded `fetch_open` args have none).
    - `pidroid_context_names_the_call`: after `__pidroidSetCallLookup(c => c === ctx ? k : undefined)`, `fetch(url, {pidroidContext: ctx})` sends `call: k`. A second `__pidroidSetCallLookup` throws `TypeError`.
  - `approvals.rs`:
    - `raw_host_is_gone_after_boot`: `debug_eval_untrusted("typeof globalThis.__host")` after start gives `"undefined"`. Add the test hook `Agent::debug_eval_untrusted(src) -> String`, which loads a module `probe:<n>` with `Trust::Untrusted` and returns its default export as a string.
    - Keep `ask_parks_then_allow_once_runs` and `parallel_calls_do_not_share_a_lease` passing unchanged.
  - `web_fetch.rs` `once_lease_covers_web_fetch`: an `Allow(Once)` answer on a `web_fetch` card lets the fetch through (the end-to-end path through `pidroidContext`).
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm run build && npm run build:conformance && cd ../core && cargo test -p pidroid-core --features test-hooks --test broker --test egress --test shims --test approvals --test web_fetch`. Expected: FAIL.
- [ ] **Step 3: Implement it.**
  - The token map lives in `Broker`: `Mutex<HashMap<String, String>>`, plus a reverse index for `cancel_task`.
  - The fetch shim keeps a private `lookup` variable set by `__pidroidSetCallLookup`, which deletes itself from `globalThis` on its first call.
  - `approvals.ts` registers `callOf` at module load. It runs before any extension, since the bundle loads first.
  - Update the `fetch` comment in `globals.js` and `docs/extensions.md`'s note about passing `context`.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: leases named by Rust-minted tokens; fetch names its call by context (Phase 2 entry)"`.

### Task 2: Narrow notice grants; a private body table for media; reserved `/shared` reads

Closes the entry conditions "`grant_from_notice` mints `Target::Any`" and "fs notice grants are mount-wide" (1d), "media downloads use the runtime's egress body table" (1d-R34), and "concurrent `/shared` reads" (1b).

**Files:**
- Modify: `broker/mod.rs` (notice detail stores the refused request; `grant_from_notice` targets it), `egress/mod.rs` (`Egress::private_fetch`), `media.rs` (uses it), `vfs/readers.rs`, `vfs/shared.rs`
- Test: `tests/broker.rs`, `tests/ui_inbox.rs`, `tests/media.rs`, `tests/vfs.rs`

**Interfaces:**
- Produces:

```rust
// The CapabilityRequired notice detail gains "request": <wire CapabilityRequest>, dedupe key "<capability> <params>".
// grant_from_notice target: Fs -> Target::FsPrefix(<the refused path>); every other capability unchanged
// (net:<origin> is already origin-wide; device:share / intents.open stay card-only).
impl Egress { pub fn private_fetch(self: &Arc<Self>) -> PrivateFetch; }   // its own body table; same policy, audit and SSRF checks
pub struct PrivateFetch { /* open(url, method) -> head with id; read(id); abort(id) */ }
// vfs/readers.rs
pub(crate) struct MemoryReservation;   // counted against MAX_SHARED_READER_BYTES until dropped or converted
impl Handles { pub(crate) fn reserve_memory(&mut self, bytes: u64) -> Result<MemoryReservation, FsError>; }
```

- [ ] **Step 1: Write the failing tests.**
  - `ui_inbox.rs`:
    - `fs_notice_grant_covers_only_the_refused_path`: a refused `fs:/shared:read` of `/shared/Photos/a.jpg` makes a notice. `grant_from_notice(id, Always)` mints `FsPrefix("/shared/Photos/a.jpg")`. A read of `/shared/Photos/b.jpg` still gives `CapabilityRequired`.
    - `notices_dedupe_per_path`: two refusals of the same path make one notice, and two paths make two.
  - `media.rs` `media_bodies_are_not_runtime_bodies`: while a Home image download is open (a mock that stalls the body), the runtime's `fetch_read {id}` for every id from 1 to 10 gives `BadHandle` or `not_found`, and the download completes.
  - `vfs.rs` `concurrent_shared_reads_reserve_first`: a test provider that blocks reads, with four concurrent opens of 32 MiB `/shared` files under the 64 MiB budget. Exactly two succeed and two give `LimitExceeded`. Once the readers close, the budget is back to 0.
- [ ] **Step 2: Run them and confirm they fail.** Run `cargo test -p pidroid-core --features test-hooks --test ui_inbox --test media --test vfs --test broker`. Expected: FAIL.
- [ ] **Step 3: Implement it.**
  - `shared::read` takes a `MemoryReservation` (reserved from the stated size before the provider reads) instead of `room`. `Handles::insert_memory` converts the reservation into the reader's count; dropping it on error gives the bytes back.
  - `PrivateFetch` shares `Inner`'s client and policy, but owns its body map. Its audit rows carry `ext: "media"`.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "fix: narrow notice grants, private media bodies, reserved /shared reads (Phase 2 entry)"`.

### Task 3: The background awake cap and bounded failed resumes

Closes the entry conditions "Rust-side cap on total awake time driven by wake hints" and "a resume failing with `BadResult` keeps renewing the wakelock" (1b).

**Files:**
- Modify: `app.rs` (active-since tracking, failed-resume count), `waker.rs` (`AWAKE_CAP_MS`, `MAX_FAILED_RESUMES`), `policy/mod.rs` (`NoticeKind::AwakePaused`), `ui/inbox.rs` (notice copy)
- Test: `tests/app.rs`, `tests/agent_lifecycle.rs`

**Interfaces:**
- Consumes: `waker::plan(wake, now, paused)`, the user-Stop pause (1b), `ManualClock`.
- Produces:

```rust
pub const AWAKE_CAP_MS: u64 = 3_600_000;
pub const MAX_FAILED_RESUMES: u32 = 3;
// App: active_since_ms: Option<u64> (set when wake.active turns true with no UI attached; cleared when inactive or a UI
// attaches); at now - active_since >= AWAKE_CAP_MS: pause as after a user Stop (cleared by app_opened) + AwakePaused notice.
// consecutive non-RuntimeRestarted resume failures >= MAX_FAILED_RESUMES: the wake used for the plan becomes
// { active: false, at_ms: Some(now + 3_600_000) }; a successful resume resets the count.
```

**Keep going (owner, 2026-11-28):** when the cap pauses work, Android also posts a notification ("PiDroid paused
background work after an hour" with a **Keep going** action). Keep going clears the pause and starts a new 60-minute
window without opening the app; opening the app does the same. Use `NotificationCompat` on the existing `agent`
channel; the action goes through the same trusted path as other notification actions (unlock required, like approval
actions) and calls a new `App::keep_going()`; the notification is removed when the pause clears.

- [ ] **Step 1: Write the failing tests** (`app.rs`, `ManualClock`, `RecordingPlatform`).
  - `keep_going_restarts_the_window`: after the cap pauses, `keep_going()` clears the pause, the wakelock is held
    again, and the cap applies again 60 min later; `RecordingPlatform` saw a post and then a removal of the paused
    notification. Kotlin: a unit test that the action requires unlock and calls `keepGoing`; emulator `notify` suite
    gains `keep_going_resumes`.
  - `background_work_pauses_after_an_hour`: a fixture whose wake stays `active`, with no UI attached. At 59 min the plan holds the wakelock. At 60 min 1 s it is `WakePlan::OFF`, and one `AwakePaused` notice exists. `app_opened()` resumes and clears the pause.
  - `attached_ui_is_not_capped`: the same, with a UI attached for 2 h; the wakelock is still held.
  - `failed_resumes_stop_renewing_the_wakelock`: the test hook `fail_next_resumes(3)` makes resumes fail with `BadResult` while the last wake was active. After the third failure, the applied plan has `wakelock_ms: None` and an alarm at now + 1 h. A later successful resume restores the normal plan.
- [ ] **Step 2: Run them and confirm they fail.** Run `cargo test -p pidroid-core --features test-hooks --test app`. Expected: FAIL.
- [ ] **Step 3: Implement it** in `App::reapply`, which already computes the plan, and `App::resume`.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "feat: background awake cap and bounded failed resumes (Phase 2 entry)"`.

### Task 4: The runtime's module hook

The agent runtime gets a Rust-side module source, so later tasks can load extensions with imports. The runtime stays engine-agnostic (spec §6.3 `AgentRuntime`).

**Files:**
- Modify: `runtime/mod.rs` (`ModuleSource`, `RuntimeFactory::spawn` takes it), `runtime/quickjs.rs` (rquickjs `Resolver`/`Loader` adapters, `set_loader`), `runtime/actor.rs`, `agent.rs` (passes `NoModules` for now)
- Test: `tests/runtime_basic.rs`

**Interfaces:**
- Produces:

```rust
/// Where imports come from. `resolve` gets the importing module's name; a refusal's text becomes the JS error.
pub trait ModuleSource: Send + Sync {
    fn resolve(&self, base: &str, name: &str) -> Result<String, String>;
    fn load(&self, name: &str) -> Result<String, String>;       // ES module source
}
pub struct NoModules;                                            // refuses every import: "imports are not available"
pub trait RuntimeFactory { fn spawn(&self, limits: RuntimeLimits, host: HostTable, modules: Arc<dyn ModuleSource>) -> Result<Arc<dyn AgentRuntime>, RuntimeError>; }
```

- Module names already loaded (the bundle, `agent`) are found by QuickJS before `load` is called. A test pins this.

- [ ] **Step 1: Write the failing tests** (`runtime_basic.rs`, with a `MapModules` test source):
  - `imports_resolve_through_the_source`: module `a` imports `./b`; the source maps `("a", "./b")` to `b`, and `b` exports `x = 1`. `a`'s export reads `1`.
  - `refusal_text_reaches_js`: a refused resolve rejects the load with `RuntimeError::Js` containing the source's text.
  - `loaded_module_is_reused`: module `agent` is loaded first and exports a counter object. Module `c` imports `agent` (the source resolves the name and panics if `load("agent")` is called). `c` sees the same object.
- [ ] **Step 2: Run them and confirm they fail.** Run `cargo test -p pidroid-core --features test-hooks --test runtime_basic`. Expected: FAIL.
- [ ] **Step 3: Implement it.** The rquickjs `Loader` calls `ModuleSource::load`, then `Module::declare(ctx, name, source)`. Errors become `Exception::throw_message`.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "feat: ModuleSource hook for the agent runtime"`.

### Task 5: Manifest, snapshot and transpiler

**Files:**
- Create: `core/pidroid-core/src/ext/{mod,manifest,snapshot,transpile}.rs`
- Modify: `core/Cargo.toml` (`oxc`), `core/pidroid-core/Cargo.toml`, `runtime-js/build.mjs` (write `dist/builtins.json`: the built-in names and their tool names, from `checkBuiltins`), `runtime-js/build-plugin.mjs` (`checkBuiltins` returns the names)
- Test: `core/pidroid-core/tests/ext_manifest.rs`, `tests/ext_transpile.rs`, `tests/fixtures/ext/` (drafts: `greeter/`, `bad-*`)

**Interfaces:**
- Produces:

```rust
pub struct Manifest {
    pub name: String, pub version: String, pub description: Option<String>,
    pub entries: Vec<String>, pub test: String,
    pub capabilities: BTreeMap<String, Vec<serde_json::Value>>,   // validated declared requests (Global Constraints)
    pub tool_views: serde_json::Value,                             // 1d shape, checked by crate::a2ui's view checks
}
pub fn parse_manifest(package_json: &[u8]) -> Result<Manifest, String>;          // errors name the field
pub struct Snapshot { pub files: BTreeMap<String, Vec<u8>> }                     // relative path -> bytes
pub fn read_draft(dir: &Path) -> Result<Snapshot, String>;                       // Global Constraints caps; no symlinks
impl Snapshot {
    pub fn digest(&self) -> [u8; 32];
    pub fn manifest(&self) -> Result<Manifest, String>;          // package.json parsed; entries and test exist in files
    pub fn write_to(&self, dir: &Path) -> std::io::Result<()>;   // tmp dir + rename
}
pub fn read_installed(dir: &Path) -> Result<Snapshot, String>;
pub fn transpile(path: &str, source: &str) -> Result<String, String>;            // .ts: types stripped; .js/.mjs: parsed and returned unchanged
pub struct TranspileCache { /* dir */ }
impl TranspileCache { pub fn new(dir: PathBuf) -> Self; pub fn get(&self, path: &str, source: &str) -> Result<String, String>; }
pub const BUILTIN_EXTENSIONS: &str;     // include_str!("../../../../runtime-js/dist/builtins.json")
```

- `transpile` follows `oxc_transformer/examples/transformer.rs` with `TransformOptions::from_target("esnext")`. Parser or transformer diagnostics are refused, as the first diagnostic rendered with its file and line. `import type` and type-only specifiers are removed. TS `enum` and `namespace` work; decorators are refused.

- [ ] **Step 1: Write the failing tests.**
  - `ext_manifest.rs`:
    - `parses_the_greeter`: the fixture's manifest has `entries == ["./index.ts"]`, `test == "./test.ts"` and one capability tool.
    - `refuses_bad_manifests`, one case each, asserting the field named in the error:
      - missing `version`, bad name `Greeter`, built-in name `web-fetch`;
      - a `pi.extensions` key, an unknown `pidroid` key, a missing test file;
      - a placeholder in `mount`, `"{args.a-b}"`, a request `kind` unknown to the schema;
      - a tool view with icon `rocket`.
    - `snapshot_caps`, one fixture each:
      - 129 files, a 513 KiB file, 2 MiB + 1 byte in total, a symlink;
      - a `.wasm` file, non-UTF-8 bytes, depth 7, a segment `a b`.

      Each error names the file and the cap.
    - `digest_is_order_and_content_sensitive`: renaming a file or changing a byte changes the digest, and re-reading the same draft does not.
  - `ext_transpile.rs`:
    - `strips_types_only`: `export const f = (x: number): number => x + 1; interface I {}` transpiles to code that, evaluated in a runtime, gives `f(1) === 2`. A `.js` file comes back byte-equal.
    - `reports_syntax_errors_with_line`: `let x: = 1;` gives an error containing `index.ts:1`.
    - `cache_hits_by_content`: the second `get` with the same source does not call oxc (a counting test hook), and a changed source does.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm run build && cd ../core && cargo test -p pidroid-core --test ext_manifest --test ext_transpile`. Expected: FAIL.
- [ ] **Step 3: Implement it.** Manifest validation uses `serde_json` plus `crate::broker::capability`'s parsing for literal requests, and the existing `a2ui` tool-view checks.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: extension manifest, snapshot and oxc transpiler"`.

### Task 6: Extension store, pins and proposals in `policy.db` v4

**Files:**
- Modify: `policy/schema.rs` (version 4, tables below), `ext/mod.rs` (`ExtensionStore`), `datadir.rs` (`ext-staging`, `cache/ext-js`), `export.rs` (restore keeps `extensions` rows, drops `ext_proposals` and staging)
- Test: `tests/ext_store.rs`, `tests/policy.rs`, `tests/export.rs`

**Interfaces:**
- Produces:

```sql
CREATE TABLE extensions (
    name TEXT NOT NULL, version TEXT NOT NULL, digest TEXT NOT NULL, manifest_json TEXT NOT NULL,
    installed_ms INTEGER NOT NULL, seq INTEGER NOT NULL,     -- install order
    active INTEGER NOT NULL DEFAULT 0, load_error TEXT,
    PRIMARY KEY (name, version));
CREATE UNIQUE INDEX extensions_active ON extensions(name) WHERE active = 1;
CREATE TABLE ext_proposals (
    id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE, version TEXT NOT NULL, digest TEXT NOT NULL,
    card_json TEXT NOT NULL, created_ms INTEGER NOT NULL);
```

```rust
pub struct ExtensionVersion { pub name: String, pub version: String, pub digest: String, pub manifest: Manifest,
                              pub installed_ms: u64, pub active: bool, pub load_error: Option<String> }
impl ExtensionStore {
    pub fn versions(&self) -> Result<Vec<ExtensionVersion>, ExtError>;             // by name, then seq
    pub fn active(&self) -> Result<Vec<ExtensionVersion>, ExtError>;               // in seq order of each name's first install
    pub fn stage(&self, snap: &Snapshot, card: &ProposalCard) -> Result<String, ExtError>;  // proposal id; replaces the name's pending one
    pub fn install(&self, proposal: &str) -> Result<ExtensionVersion, ExtError>;  // copy staging -> vfs/extensions/<n>/<v>, re-digest == pin, insert (inactive)
    pub fn set_active(&self, name: &str, version: Option<&str>) -> Result<(), ExtError>;   // None: disable the name
    pub fn set_load_error(&self, name: &str, version: &str, err: Option<&str>) -> Result<(), ExtError>;
    pub fn verify(&self, v: &ExtensionVersion) -> Result<Snapshot, ExtError>;    // read_installed + digest == pin, else ExtError::PinMismatch
    pub fn reject(&self, proposal: &str) -> Result<(), ExtError>;
}
// Audit kinds: ExtensionProposed {name, version, digest}, ExtensionInstalled {..}, ExtensionEnabled {name, version}, ExtensionDisabled {name}
```

- [ ] **Step 1: Write the failing tests.**
  - `ext_store.rs`:
    - `install_copies_exactly_the_stage`: stage `greeter`, install it. `vfs/extensions/greeter/1.0.0` equals the snapshot, the row's digest equals `snapshot.digest()`, and the staging directory is gone.
    - `version_is_immutable`: staging `greeter` 1.0.0 again after its install is refused with `version 1.0.0 of greeter is already installed`.
    - `one_active_version_per_name`: `set_active("greeter", Some("1.0.1"))` makes 1.0.0 inactive.
    - `tampered_files_fail_the_pin`: a byte changed under `vfs/extensions/greeter/1.0.0` gives `PinMismatch` from `verify`.
    - `pending_cap_and_replacement`: a ninth name is refused, and a second proposal for a name replaces the first (its staging dir is removed).
  - `policy.rs` `version_3_refused`: a v3 database is refused with the "delete the data directory" text.
  - `export.rs` `restore_keeps_pins_and_checks_them`: export with greeter installed, then restore. `versions()` lists it, `verify` passes, and with one restored file altered, `verify` gives `PinMismatch`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cargo test -p pidroid-core --features test-hooks --test ext_store --test policy --test export`. Expected: FAIL.
- [ ] **Step 3: Implement it.** Install writes to `<v>.tmp`, fsyncs, renames to `<v>` and fsyncs the parent, then inserts the row in one `policy.db` transaction (a crash leaves either nothing or both). A stale `<v>.tmp` is removed at start.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "feat: extension store, pins and proposals (policy.db v4)"`.

### Task 7: The module loader, `installExtension`, and loading at start

Closes the entry condition "Rust binds extension identity (audit `ext`)" (1d T1).

**Files:**
- Create: `ext/loader.rs`, `runtime-js/src/extensions.ts`
- Modify:
  - runtime-js: `runtime-js/src/entry.ts` (exports `virtualModules`, `pidroidBind`, `installExtension`, `uninstallExtension`), `runtime-js/src/builtins/install.ts` (its tool map becomes `toolOwners`, shared with `extensions.ts`), `runtime-js/src/harness-adapter.ts` (keeps `registry`; `Stamp` re-appended last after each install), `runtime-js/build.mjs` (writes `dist/import-map.json`);
  - core: `agent.rs` (start loads active extensions after `boot`, before `resume`; the `ext` name check on host fns), `ext/mod.rs`.
- Test: `tests/ext_loader.rs` (`[[test]]`, test-hooks), `runtime-js/test/extensions.test.mjs`, fixtures under `tests/fixtures/ext/`

**Interfaces:**
- Consumes: `ModuleSource` (Task 4), `ExtensionStore::active/verify/set_load_error/set_active` (Task 6), `TranspileCache` (Task 5), `installBuiltin`'s `stampTool` and `declareCapabilities` (1d, 1a).
- Produces:

```text
Module names:  agent                              the bundle
               ext:<name>@<version>/<relpath>     an extension file
               install:<name>@<version>           generated: imports the entries, exports install(caps)
               pidroid:<m>@<name>                 generated per extension: `import { pidroidBind } from "agent";
                                                  export const { <keys> } = pidroidBind("<m>", "<name>");`
               <spec>                             generated per import-map spec: `import { virtualModules } from "agent";
                                                  const m = virtualModules["<spec>"]; export const { <names> } = m;`
Import map (dist/import-map.json, {virtual: {spec: [export names]}, pidroid: {m: [keys]}}):
  @earendil-works/pi-durable, @earendil-works/pi-durable/tools, @earendil-works/pi-schema,
  @earendil-works/chord/context, @a2ui/agent; pidroid:surface, pidroid:device.
  Type-only imports of other packages (e.g. `import type … from "@earendil-works/pi-ai"`) are erased by Task 5.
Resolver (base -> name):
  ext:X@V/p   "./…" or "../…" inside X@V: exact, +.ts, +.js, /index.ts, /index.js, the first present in the snapshot;
              escaping X@V -> "import <name> escapes the extension"
              a spec in the map -> itself; pidroid:<m> -> pidroid:<m>@X; anything else ->
              "unknown import <name> (available: <map specs>, pidroid:surface, pidroid:device)"
  install:X@V the entries' ext: names, and agent
  pidroid:*@X, a virtual spec   agent only
  anything else                 refused
```

```ts
// src/extensions.ts
export function installExtension(name: string, version: string, entries: object[], capabilities: Record<string, unknown[]>): { tools: string[] };
//   throws: `entry <i> must export one extension named "<name>"`, `tool "<t>" is already provided by <owner>`,
//   `capabilities name "<t>", which <name> does not define`. Checks all of these before registry.install (old version untouched on throw).
export function uninstallExtension(name: string): void;
export function fillRequests(templates: unknown[], args: JsonObject, cwd: string): CapabilityRequestJson[];   // Global Constraints rules
// src/entry.ts
export const virtualModules: Record<string, object>;
export function pidroidBind(module: "surface" | "device", ext: string): object;
```

```rust
impl Agent {
    /// Loads each active extension in order (verify pin, load install:<n>@<v>, call install).
    /// JS error: set_load_error + set_active(name, None) + ExtensionFailed notice, then go on.
    /// CpuBudgetExceeded / HeapExhausted: the same, then the runtime is discarded and the start is
    /// retried without it (at most once per extension).
    async fn load_extensions(&self) -> Result<(), AgentError>;
}
// Host fns taking `ext` (surface_update, device_call, ext_propose): a name not in BUILTIN_EXTENSIONS and not active -> "BadHandle: unknown extension <x>".
```

- [ ] **Step 1: Write the failing tests.**
  - `extensions.test.mjs` `fill_requests`, one case each:
    - fs `{args.path}` relative to cwd `/workspace` gives `{kind:"fs",mount:"/workspace",op:"write",path:"/workspace/a.md"}`;
    - net `{url:"{args.url}"}` gives `origin` and the normalized `url`;
    - a missing argument, a non-string argument, `ftp:` and `/elsewhere/x` drop the request;
    - device `args.path` is filled.
  - `ext_loader.rs`. Each test installs fixtures through `ExtensionStore` + `set_active`, then starts the agent with the scripted mock provider.
    - `greeter_tool_runs`: the hello-tool fixture calls `greet`. The result is `Hello, Ada!`, and its details carry `_pidroid: {ext: "greeter", ver: "1.0.0"}`.
    - `virtual_modules_are_the_bundle_instances`: fixture `probe-ident` installs `hook(ToolTask, { beforeTool })`, with `ToolTask` from its own import of `@earendil-works/pi-durable`, blocking `greet` with `blocked by probe`. A `greet` call returns that block text, which only happens if the token is the bundle's own instance.
    - `pidroid_instance_carries_the_rust_name`: fixture `notifier` calls `notify`; the audit row's `ext` is `notifier`. A `device_call` debug host call with `ext: "ghost"` gives `BadHandle: unknown extension ghost`.
    - `resolver_refuses_escapes_and_unknown_imports` (Review Focus 3): fixtures importing `../../greeter/1.0.0/index.ts`, `agent`, `pidroid:device@greeter`, `fs` and `left-pad`. Each ends inactive, with a `load_error` naming the import and an `ExtensionFailed` notice, while `greeter` still loads.
    - `tool_name_collision_refused` (Review Focus 4): a fixture defining `write`. Its load error is `tool "write" is already provided by fs-tools`, and the built-in `write` still writes with its 1d stamp.
    - `hanging_extension_load_is_turned_off` (Review Focus 2): a fixture with top-level `while (true) {}`. Start completes (one runtime restart), the fixture is inactive with reason `it used too much time or memory while loading`, a turn in an existing conversation completes, and a second `start` does not restart the runtime.
    - `heap_bomb_load_is_turned_off`: the same with `const a = []; for (;;) a.push(new Array(1e6))`.
    - `declared_capability_parks_then_runs`: fixture `ask-before-sharing` (the 1d example plus its `package.json`; Task 10 ships the same files in `/resources`). A `share_file` call shows an approval card with the path; `Allow(Once)` runs it once.
    - `pin_mismatch_turns_off`: alter a file of an active version, then start. The version is inactive with `its files no longer match what you installed`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm run build && npm test && cd ../core && cargo test -p pidroid-core --features test-hooks --test ext_loader`. Expected: FAIL.
- [ ] **Step 3: Implement it.**
  - `ExtModules` implements `ModuleSource`. Its snapshot map is filled per load from `verify`'s `Snapshot`, so the loader never reads disk after the pin check.
  - Load order: `boot` → `load_extensions` → `resume` (spec §7.2: "re-registers enabled extensions before `harness.resume()`").
  - `installExtension`:
    - finds the extension values like `build-plugin.mjs`'s `isExtension`;
    - stamps tools with `stampTool`;
    - registers `declareCapabilities(tool, (args, cwd) => fillRequests(t, args, cwd))`;
    - calls `registry.install`, which replaces a same-name extension in place (pi-durable `types.d.ts` L477);
    - then calls `registry.uninstall(Stamp)` + `registry.install(Stamp)`, so `Stamp` stays last.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: extension module loader, import map and installExtension (Phase 2 entry: Rust-named instances)"`.

### Task 8: Proposals and hot install

**Files:**
- Create: `ext/proposal.rs`, `runtime-js/src/builtins/extension-install/{index.ts,package.json}`
- Modify:
  - core: `agent.rs` (host fn `ext_propose`; `Agent::activate`, `Agent::deactivate`), `ui/app.rs` (`answer_extension_proposal`, `set_extension_active`, `extensions`, watch), `ui/api/{mod,types}.rs` (frb), `ui/inbox.rs` (proposals in `UiInbox`), `policy/mod.rs` (`ExtensionFailed`), `core/Cargo.toml` (`similar`);
  - runtime-js: `harness-adapter.ts` (installs the built-in).
- Test: `tests/ext_propose.rs` (`[[test]]`, test-hooks), `tests/fixtures/anthropic_tool_propose.sse`, `tests/fixtures/host_table.txt`

**Interfaces:**
- Consumes: Tasks 5–7.
- Produces:

```ts
// built-in "extension-install", tool propose_extension({ name }) — replay "unsafe".
// Reads /workspace/ext-drafts/<name>/package.json through api.env; checks pidroid.toolViews with @a2ui/agent's
// validatePayload (the 1d collectToolViews rule) -> tool error naming the tool on failure; then
// hostCall("ext_propose", { ext: "extension-install", call, name }) -> { proposalId, version, digest }.
// Output: "Proposed <name> <version>. The user reviews it in the Inbox; it is not installed until they approve."
```

```rust
pub struct ProposalCard {
    pub name: String, pub version: String, pub previous: Option<String>,   // the active version, if any
    pub description: Option<String>, pub digest12: String,
    pub capabilities: Vec<CapabilityChange>,     // per tool: { tool, request (described with the card template), change: Added | Removed | Same }
    pub files: Vec<(String, u64)>, pub diff: String, pub diff_truncated: u64,   // similar unified diff vs previous, or the new files
    pub tests: String,                           // "not run" (plan 2b fills it)
}
pub fn propose(store: &ExtensionStore, draft: &Path) -> Result<(String, ProposalCard), String>;
impl App {
    pub async fn answer_extension_proposal(&self, id: String, install: bool) -> Result<(), AppError>;  // trusted UI only
    pub async fn set_extension_active(&self, name: String, version: Option<String>) -> Result<(), AppError>;
    pub async fn extensions(&self) -> Result<Vec<UiExtension>, AppError>;
}
impl Agent {
    /// Hot load: verify, load install:<n>@<v>, call install; only then set_active. On failure the
    /// previous active version stays installed in the registry and active.
    pub async fn activate(&self, name: &str, version: &str) -> Result<(), AgentError>;
    pub async fn deactivate(&self, name: &str) -> Result<(), AgentError>;   // uninstallExtension + set_active(None)
}
// frb: UiExtensionProposal (card fields as strings and lists), UiExtension { name, active: Option<String>,
//      versions: Vec<UiExtensionVersion { version, digest12, installed_ms: i64, load_error: Option<String> }> },
//      UiInbox gains `extensions: Vec<UiExtensionProposal>`; watch_extensions(sink)
```

- [ ] **Step 1: Write the failing tests** (`ext_propose.rs`). The scripted model writes `greeter` into `/workspace/ext-drafts/greeter/` with `write` calls, then calls `propose_extension` (fixture `anthropic_tool_propose.sse`).
  - `proposal_card_shows_the_snapshot`: `UiInbox.extensions` has one card with name, version, `previous: None`, the description, one `Added` capability line, the files, a diff of the new files, `tests: "not run"`, and the digest12 of the staged snapshot.
  - `install_uses_the_snapshot_not_the_draft` (Review Focus 1): after the card exists, the test overwrites the draft's `index.ts` (greeting `Bye`). It answers install, and the next turn's `greet` says `Hello`. `vfs/extensions/greeter/1.0.0/index.ts` equals the staged text.
  - `update_shows_capability_and_source_diff`: greeter 1.0.1 adds a `net` declaration and edits one line. The card has `previous: Some("1.0.0")`, one `Added` net line plus the unchanged ones as `Same`, and a unified diff with exactly that `-`/`+` pair.
  - `failed_update_keeps_the_old_version` (Review Focus 5): 1.0.1 throws at top level. Answering install keeps 1.0.0 active, and `greet` still answers. 1.0.1 is listed with its `load_error`, and an `ExtensionFailed` notice exists.
  - `rollback_and_disable`: `set_extension_active("greeter", Some("1.0.0"))` after 1.0.1 makes the next `greet` use 1.0.0's text. `None` removes the tool: the model sees no `greet`, and an old conversation's call returns Durable's unknown-tool result.
  - `reject_removes_the_card`: `answer_extension_proposal(id, false)` removes the card and staging, with one audit row.
  - `propose_refuses_bad_drafts`: a missing draft, a manifest error and a 513 KiB file. Each is a tool error with the Task 5 text, and no card is made.
  - `no_runtime_path_installs`: `host_table.txt` gains only `ext_propose`. No host function answers a proposal, and the runtime cannot reach `ExtensionStore::install` (pinned like `no_host_fn_answers_approvals`).
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm run build && cd ../core && cargo test -p pidroid-core --features test-hooks --test ext_propose`. Expected: FAIL.
- [ ] **Step 3: Implement it.** `ext_propose` resolves `/workspace/ext-drafts/<name>` with the VFS's own `resolve(path, FsOp::Read, call)`, which authorizes `fs:/workspace:read` with the call's lease, so a revoked read also blocks proposals. It then reads the resolved disk directory with `read_draft`.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: propose_extension, trusted proposals and hot install with rollback"`.

### Task 9: Trusted UI: the install card, Settings → Extensions, tool views of installed versions

**Files:**
- Create: `ui/lib/trusted/extension_card.dart`, `ui/lib/settings/extensions_page.dart`
- Modify:
  - ui: `ui/lib/inbox/inbox_page.dart`, `ui/lib/settings/settings_page.dart` (an "Extensions" tile), `ui/lib/conversation/conversation_page.dart` (re-reads tool views on each `watchExtensions` event), `ui/lib/trusted/notice_card.dart` (the `ExtensionFailed` action "Open Extensions"; the faulted-task notice gains "Turn off <ext>" when `report.extension` is an installed extension), `ui/lib/gateway/{gateway,rust_gateway}.dart`, `ui/test/fake_gateway.dart`;
  - core: `ui/app.rs` (`tool_views()` merges built-ins with every installed version's views, keyed `<ext>@<ver>` as 1d).
- Test: `ui/test/extension_card_test.dart`, `ui/test/extensions_page_test.dart`, `ui/test/tool_view_test.dart`, `ui/test/goldens/extension_card.png`, `core/pidroid-core/tests/tool_views.rs`

**Interfaces:**
- Consumes: Task 8's frb types and calls; `TrustedFrame` (1c); `AgentContentFrame` rules (1d).
- Produces: `ExtensionCard({required UiExtensionProposal proposal, required Gateway gateway})` and `ExtensionsPage({required Gateway gateway})`.
  - **Card layout:**
    - inside `TrustedFrame` (reserved styling, lock badge);
    - title `Install <name> <version>?`, or `Update <name> <previous> → <version>?`;
    - the description as untrusted plain text marked `The extension says`;
    - "Capabilities" with `+`/`−` markers, a "Files" count and "Source changes" (monospace, collapsed after 40 lines, "Show all");
    - "Tests: not run" and the digest;
    - buttons `Install` and `Reject`.
  - **Extensions page:** one row per name, showing the active version or `Off`. A row expands to its versions, with `Use this version`, `Turn off`, and a version's load error as plain text.

- [ ] **Step 1: Write the failing tests.**
  - `extension_card_test.dart`:
    - `install_calls_the_trusted_answer`: `Install` calls `answerExtensionProposal(id, true)` once, and a double tap is ignored.
    - `untrusted_text_is_plain`: a description `**bold** [x](http://e)` renders literally, with no link.
    - `update_title_and_diff_markers`, plus a golden.
  - `extensions_page_test.dart`:
    - `rollback_calls_set_active`: `Use this version` on 1.0.0 calls `setExtensionActive("greeter", "1.0.0")`.
    - `turn_off_calls_set_active_none`.
    - `load_error_shown_plain`.
  - `tool_view_test.dart` `installed_version_view_used`: a row stamped `{ext: "greeter", ver: "1.0.1"}` uses that version's view; a row stamped `1.0.0` uses 1.0.0's.
  - `tool_views.rs` `installed_views_merge`: `App::tool_views()` holds the built-ins plus `greeter@1.0.0` and `greeter@1.0.1`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd ui && flutter test test/extension_card_test.dart test/extensions_page_test.dart test/tool_view_test.dart`, then `cd ../core && cargo test -p pidroid-core --features test-hooks --test tool_views`. Expected: FAIL.
- [ ] **Step 3: Implement it.** Regenerate frb (`flutter_rust_bridge_codegen generate`) and update the goldens with `flutter test --update-goldens test/extension_card_test.dart`.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core ui && git commit -m "feat: trusted extension card, Settings → Extensions and installed tool views"`.

### Task 10: Agent docs, the installable example, and the entry-condition check

**Files:**
- Modify:
  - `runtime-js/agent-docs/docs/extensions.md`:
    - the top note becomes the real flow: draft under `/workspace/ext-drafts/<name>`, `propose_extension`, the user installs from the Inbox; tests run from plan 2b;
    - "Extension Locations": installs live under `/extensions/<name>/<version>`, every version is kept, rollback is in Settings;
    - "Available Imports": the exact import map, type-only imports of other packages, and `fetch(url, { signal: context.abortSignal, pidroidContext: context })`;
    - "Declaring capabilities": the final format, with "provisional" removed and the two derived-field rules added;
  - `docs/how-pi-works.md` (one paragraph on install).
- Create: `runtime-js/agent-docs/examples/extensions/ask-before-sharing/{package.json,index.ts,test.ts}` (the example as an installable draft; the old single file moves here, its comment pointing at `package.json`). `test.ts` is a minimal Durable test that plan 2b will run.
- Modify: `runtime-js/scripts/resources.mjs` (ships the directory), `docs/superpowers/plans/2026-11-28-pidroid-v2-phase2a-extension-loader.md` ("Entry conditions closed" below, filled in with commit ids).
- Test: `runtime-js/test/agent-docs.test.mjs`, `core/pidroid-core/tests/resources.rs`, `core/pidroid-core/tests/ext_loader.rs` (`declared_capability_parks_then_runs` uses this example)

**Interfaces:**
- Consumes: everything above.

- [ ] **Step 1: Write the failing tests.**
  - `agent-docs.test.mjs`:
    - `extensions_doc_matches_the_loader`: every spec in `dist/import-map.json` appears in the "Available Imports" table, and the doc contains `pidroidContext` and no `provisional`.
  - `resources.rs` `example_draft_shipped`: `/resources/examples/extensions/ask-before-sharing/package.json` exists, and `parse_manifest` accepts it.
  - A Rust test that copies the example from `/resources` to `/workspace/ext-drafts/ask-before-sharing`, proposes it and installs it, and then the `share_file` approval flow works end to end. This extends `declared_capability_parks_then_runs`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm run build && npm test && cd ../core && cargo test -p pidroid-core --features test-hooks --test resources --test ext_loader`. Expected: FAIL.
- [ ] **Step 3: Implement it.** Edit the docs and move the example.
- [ ] **Step 4: Verify** that every entry condition is closed. Run `scripts/test.sh`. Expected: PASS. Then fill in the "Entry conditions closed" table below, one row per condition with its task, test name and commit, and add a Pixel checklist line to `ui/android/README.md`: "draft, propose, install and run an extension, then roll it back".
- [ ] **Step 5: Commit.** Run `git add runtime-js core ui/android/README.md docs && git commit -m "docs: extensions install flow, installable example, Phase 2 entry conditions closed"`.

---

## Entry conditions closed

Commit: the commit that introduced the test, or, for an older test, the assertions that close the condition.

| Condition (source) | Task | Test | Commit |
|---|---|---|---|
| Leases bound in Rust (1a, 1b) | 1 | `lease_token_is_unguessable_and_task_ids_match_nothing` | 5283204 |
| Strip the fetch `pidroidCall` key (1d) | 1 | `pidroid_call_key_is_ignored` | 5283204 |
| Extension identity bound in Rust (1d T1; db part void since Task R) | 1, 7 | `raw_host_is_gone_after_boot`, `pidroid_instance_carries_the_rust_name` | 5283204, 63355f1 |
| `grant_from_notice` mints `Target::Any` (1d, 1c-R13) | 2 | `notice_grant` (the grant's target is `/files/x and below`) | 53f19f9 |
| fs notice grants mount-wide (1d Task 15) | 2 | `fs_notice_grant_covers_only_the_refused_path` | 53f19f9 |
| Media downloads on the runtime's body table (1d-R34) | 2 | `media_bodies_are_not_runtime_bodies` | 53f19f9 |
| Concurrent `/shared` reads (1b) | 2 | `concurrent_shared_reads_reserve_first` | 53f19f9 |
| Awake-time cap (1b) | 3 | `background_work_pauses_after_an_hour` | 1540d8b |
| `BadResult` keeps renewing the wakelock (1b) | 3 | `failed_resumes_stop_renewing_the_wakelock` | 1540d8b |

## Owner questions

Answered by the owner on 2026-11-28 ("your calls all sound good"):

1. **Freeze JS intrinsics before loading extensions?** No (`ses` lockdown not adopted; Phase 4 split is the fix).
2. **Pi packages to 1.7.0:** in plan 2b.
3. **Install sources:** agent drafts only in 2a; no "Install from a folder".
4. **Background awake cap:** 60 minutes, then pause — **plus a "Keep going" notification** (owner): see Task 3.
5. **Codemode in plan 2c:** spike A′ first; prefer it over option B if deterministic replay works on native QuickJS.

Owner decisions (2026-11-28), implemented in Task 0: root is a hidden, message-less conversation and the first real
conversation is #2; attachments belong to their conversation and are in backups; Delete conversation waits for
upstream Pi Durable deletion (earendil-works/pi#11026, PR #12562) and will delete attachments, pins and surfaces too.

## Self-review

- **Spec coverage (2a scope):**

  | Spec item | Task |
  |---|---|
  | On-device transpiling and the module loader (§7.2, §6.3) | 4, 5, 7 |
  | `package.json` `pidroid` key (§7.7, OD-23) | 5 |
  | Per-extension `pidroid:*` instances (§7.2) | 7 |
  | Re-registration before `resume()` (§7.2) | 7 |
  | Snapshot, hash, card with description, capability diff and source diff (§7.10 steps 3–5) | 8, 9 |
  | Copy to `/extensions/<name>/<version>`, pin, hot load, every version kept, one-tap rollback (§7.10) | 6, 8, 9 |
  | Tool views per version (§7.6) | 9 |
  | Core-only install and enable (§7.3) | 8 (`no_runtime_path_installs`) |
  | Pins checked after restore (§7.4) | 6 |
  | Faulted task → disable its extension (§7.10 step 5) | 9 |
  | Entry conditions | 1–3, 7 |

  Tests in the sandbox, re-tests and the authoring-loop target are plan 2b, by the overview.
- **Type consistency:**
  - `ModuleSource` (Task 4) is used by `ExtModules` (Task 7).
  - `Snapshot`, `Manifest` (Task 5) are used by `ExtensionStore` (Task 6) and `propose` (Task 8).
  - `installExtension(name, version, entries, capabilities)` (Task 7) is called from the generated `install:` module and by `Agent::activate` (Task 8).
  - `UiExtensionProposal` and `UiExtension` (Task 8) are rendered by Task 9.
  - `bindCall(context, lease)` and `callOf` (Task 1) are used by the gate, `vfsEnv`, the `pidroid:*` modules and the fetch lookup; `fillRequests` (Task 7) only builds the requests the gate sends.
- **Review Focus:** each item has its test in the owning task (Tasks 7 and 8).
- **Proportion:** the plan holds signatures, names, values and tests, and no bodies except the generated module sources, which are exact text.
