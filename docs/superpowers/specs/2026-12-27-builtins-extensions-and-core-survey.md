# Built-ins: which are extensions and which are core (pid-a2ta)

Software architect, 2026-12-27, on main f83a801f. Method: read each built-in's imports, host calls and manifest in
`runtime-js/src/builtins/`, where the runtime names a built-in (`harness-adapter.ts`, `entry.ts`), and searched the Rust
core for feature names. Nothing was run. The Rust table is from a file search, not a line-by-line read.

The test is owner decision 35: an extension uses only the official APIs (Pi Durable and the `pidroid:*` modules), and
neither the core nor another extension knows about it. Code that imports runtime internals, calls private host
functions, or that the core names is core.

## 1. Verdicts

"Internals" lists imports from `runtime-js/src/*.ts` and private host calls. "Named by core" means the runtime imports
more than the extension object and its `package.json`.

### Standalone extensions today (5)

| Built-in | Notes |
|---|---|
| docs | A prompt section only. |
| ask-user | `pidroid:ui` `ask` only. `askerName` in its manifest is honoured for built-ins only. |
| github | `pidroid:permissions` and its own API client. |
| web-fetch | `pidroid:html`; permissions from manifest templates. |
| tinfoil | `pidroid:model`, `pidroid:permissions`. Ready to become an installed extension (pid-kimz). |

### Extensions after a small change (8)

| Built-in | Internals used | What is missing |
|---|---|---|
| past-conversations | one import of `../../pidroid/conversations.ts` | Import from `pidroid:conversations` instead. |
| git | `tool-paths.ts` (`toolPath`), `iso-fs.ts` (`envFs`) | A1, A2 below. |
| tickets | `approvals.ts` (`declareCapabilities`, `declareToolTraits`, `fsRequest`), `tool-paths.ts` | Move to the `permissions` export; A1. |
| device | `approvals.ts` (`declareCapabilities`), `device-tool.ts`, `tool-paths.ts`, `vfs-env.ts` (`DEFAULT_CWD`) | `permissions` export; A1, A3. |
| calendar | `approvals.ts`, `device-tool.ts`, host `time_now` | `permissions` export; A3, A4. |
| fs-search | types from `vfs-env.ts` | Type import only: export the grep types from an official place, or copy them. |
| fs-tools | `image-processor.ts` | A5. Low priority: these are Pi Durable's own tools over the file system. |
| status-line | none, but the core calls `setStatusSegment()` at the end of boot, and its surface calls `openModelPicker` | A declared slot on the extension object (pid-jlvo). `openModelPicker` is app chrome: if it stays closed to extensions (pid-sgai), call this one core. |

### Core (15)

Core primitive: the permission gate.

| Built-in | Why core |
|---|---|
| approvals (and `results.ts`) | The gate itself: `beforeTool` checks, leases, host `broker_task_ended`. |
| stamp, `install.ts` | Stamps every tool result with its owner. The loader, not an extension. |
| request-grant | Asks the gate for a grant from templates (`resolveTemplate`). A core module on the gate. |

Core modules built on the primitives. Each should be one self-contained folder with a narrow interface.

| Built-in | Why core |
|---|---|
| a2ui (`render_ui`) | `entry.ts` and the harness call `compileUi`, `rebuildState`, `uiTurn`, render history; `ui-feed.ts` kinds. `pidroid:surface` is its official face. |
| codemode | Creates the script sandbox (`codemode-remote.ts`); the harness calls `closeCodemode`; records renders into a2ui. |
| attachments | The harness uses `USER_INPUT_KIND`, `userContent`, `refitAttachment`; image budget. |
| conversation-meta | Host `ui_conversations`; the harness uses ten of its exports. `pidroid:conversations` is its official face. |
| working-folder | Part of the folder-per-conversation feature (`conversation-folder.ts`). Move beside it. |
| user-instructions | Host `user_instructions_get`. |
| skills | Host `skills_check`, `skills_extension_dirs`, `skill_propose`, `ui_skills`; the harness primes and stops it and builds invocations. |
| prompt-templates | The composer expands templates through the harness; imports `skills/format`. |
| extension-install | Host `ext_propose`, `ext_edit`; uses a2ui's compiler. |
| source-edit | Host `source_propose`. |
| mcp-http | Host `mcp_config`, `mcp_status`, `mcp_unauthorized`; installs runtime extensions; `entry.ts` exports `mcpChanged`, `mcpReconnect`. Partly deliberate (owner decisions 3 and 11). |
| schedule | Host `time_*`; its own task kind and feed kinds; its own permission root in Rust; the waker. Scheduling (waking the app at a time) is a core primitive; the tools are a module on it. |

Proposed move: the core entries leave `runtime-js/src/builtins/` for a folder of their own (for example
`runtime-js/src/core/<name>/`) and stop being presented as PiDroid extensions, as AGENTS.md asks. They are still
registered with Pi Durable through a Durable extension where Durable needs that.

## 2. Official APIs that are missing

| Id | API | Needed by | Today |
|---|---|---|---|
| A1 | Resolve a tool's path argument against the conversation's working folder | git, tickets, device | `tool-paths.ts` `toolPath` |
| A2 | A file-system object for libraries (isomorphic-git) over the conversation's files | git (also source-edit and skill fetch, which are core) | `iso-fs.ts` `envFs` |
| A3 | Device request builder in `pidroid:permissions`, and the device result helpers | device, calendar | `approvals.ts` `deviceRequest`, `device-tool.ts` |
| A4 | Time in the user's zone: now, local, resolve | calendar (and schedule) | host `time_now`, `time_local`, `time_resolve` |
| A5 | Image resizing | fs-tools (attachments is core) | `image-processor.ts` |
| A6 | Tool traits without the internal call (`untrustedContent`) | tickets, calendar | Already in the `permissions` export; move the callers to it. |

Not needed as APIs: custom feed entry kinds are Phase 8b (pid-qyiv).

## 3. For the extension object (pid-jlvo)

What built-ins do at load or boot today, which a field on the extension object would have to cover:

1. Commands, the tap handler and slot surfaces: side effects of `pidroid:ui` at load. status-line's slot is set by a
   function the core calls after boot. A declared `slots` field removes that.
2. Model providers: module exports matched against `pidroid.providers` in the manifest.
3. Computed permissions: the module's `permissions` export, matched against `pidroid.declares`.
4. Start and stop: skills, prompt-templates, mcp-http, codemode and conversation-meta each export prime, stop or
   changed functions the harness calls. These are core today, but an installed extension that holds a connection has
   the same need. Check what Pi Durable's extension object offers before adding a field.
5. Stay in `package.json`, not on the object: everything the trusted side reads before any of the extension's code
   runs (`capabilities`, `declares`, `secrets`, `providers`, `toolViews`, `askerName`, `renamedTools`). The install card
   is built from the manifest, and Rust must not have to run the code to know what it asks for (rule 1).

The object should carry no field that only a built-in may use. `askerName` is the one such key today.

## 4. Feature-specific code in the Rust core

| Feature | Where | Verdict |
|---|---|---|
| git, GitHub, Tinfoil | Gone from the request path after 2.4.0. Left: the 2.3.0 migration strings in `policy/schema.rs`, and tests. | Done. Keep the migration. |
| Scheduling | `broker/path.rs` (`Root::Schedules`), `broker/request.rs` (argument limits), `broker/grants.rs`, `waker.rs`, feed kinds in `ui/conversation.rs` | Core primitive. Keep, as one module. |
| MCP | `egress/mcp.rs`, `mcp/`, `signin/` | Core, deliberate (owner decisions 3 and 11). |
| Anytype | `anytype/`, a gate in `egress/mod.rs`, Inbox and Settings text | The one named third-party product left in Rust. It is the owner's fork and local pairing, so it cannot be a plain extension today. Decide with the trusted-side design (pid-32cv). |
| Skills and templates | `skills.rs`, `skills/`, `agent/skill_fetch.rs`, `ext/skills.rs`, `templates.rs` | Core module: user-approved installs and the user job. |
| Device and calendar | `device/`, `broker/clock.rs` | Core primitive (Android access). The tools on it can be extensions. |
| Script sandbox | `codemode.rs`, `codemode/` | Core primitive. |
| Surfaces | `a2ui.rs`, `surfaces.rs`, `ui_slots.rs`, `ui_runs.rs` | Core primitive. |
| Source and extension proposals | `jsbuild/`, `ext/` | Core (self-modification, owner decision 34). |
| HTML to text | `html_text.rs`, `convert.rs` | Core primitive behind `pidroid:html`. |

## 5. Follow-up tickets to file

1. Move the core modules out of `builtins/` (section 1), one PR, no behaviour change. After pid-jlvo's build.
2. Add A1 to A5 as official APIs. A1 and A2 first: git needs them.
3. Move tickets, device and calendar to the `permissions` export.
4. Small: past-conversations import; fs-search types.
5. Decide status-line (extension with a declared slot, or core) in pid-jlvo.
6. Decide Anytype in pid-32cv.

Order: the pid-jlvo design, then its build, then tickets 1 to 4. Tickets 2 and 3 can run in parallel with each other.
