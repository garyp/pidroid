# PiDroid v2: post-v1 backlog

> Open work is tracked as tickets in `.tickets/` since 2026-12-13 (`scripts/tk`, conventions in CLAUDE.md); this
> file keeps the background.

Features and follow-ups the owner has asked to keep for after v1. Each needs its own design and an upstream check
(latest docs and APIs) before building.

## Multiple conversations side by side (owner, 2026-11-28)

Work on several conversations at once:

- Switch back and forth between open conversations easily.
- On Android, open conversations in split-screen / multi-window, and give each conversation ("document") its own
  entry in the app switcher (Recents) instead of one entry for the whole app. Look at Android's document-centric
  Recents support (e.g. `documentLaunchMode` / `FLAG_ACTIVITY_NEW_DOCUMENT` with `FLAG_ACTIVITY_MULTIPLE_TASK`,
  `ActivityManager.AppTask`, per-task `TaskDescription`) and current multi-window guidance, and check how Flutter
  supports several activities/engines or windows.
- Later, on desktop: a separate window per conversation.

Today (plan 1d) one shell shows one selected conversation; selection and feed switching live in Rust
(`open_conversation`, one feed). This feature needs per-window selection and feeds.

## Share-in (owner, 2026-11-28)

Receiving files from other apps through Android's share sheet (ACTION_SEND / SEND_MULTIPLE). Removed in plan 1d
Task 11b; the composer's pickers stay. See the plan 1d Task 11 notes.

## Media follow-ups

- Direct media links in surfaces instead of loading every image, video and audio file through Rust (owner asked to
  discuss later).
- AVIF over about 2000 px a side gets no bitmap from the emulator's AV1 decoder through `MediaMetadataRetriever`;
  check on a phone (Pixel item 33). (`MediaMetadataRetriever` does not decode JPEG, PNG, WebP or GIF — plan 1d probe —
  so the Rust converter stays for those.)

## Upstream reports (owner may file these)

- `@a2ui/web_core`: the v1.0 `DataBindingSchema` accepts `{"path": …}` as well as `{"@path": …}`, which the v1.0
  spec and `a2ui_core` reject.
- `a2ui_flutter`: a hook to load media through the host app, so PiDroid can drop its own copy of the media widgets.

## Delete conversation (owner, 2026-11-28)

Waits for upstream Pi Durable deletion: earendil-works/pi#11026 and PR #12562 (`Harness.deleteConversations`).
Adopt it when released, with secure delete on, and delete the conversation's attachments, pins and surfaces too.

## From the owner's app notes (2026-11-29 / 2026-11-30)

- **Editable built-in extensions.** Work on updates to the bundled extensions inside PiDroid like any other
  extension, without an app update; later, a way to export those changes back into the Git source so future builds
  bundle them (design open: how in-app edits and the repository stay in sync).
- **Update any JS without reinstalling the APK.** Including moving to a new Pi Durable version by prompting the agent
  and reloading the JS bundle.
- **Two-actor architecture (open, owner 2026-12-04).** Goal: change the app from the phone without a Rust build or a
  new APK; priorities are agent behavior and tools, then screens, then security rules. Shape: an **untrusted actor**
  (Durable harness, extensions, model output in one JS environment; codemode stays its own child process), a
  **trusted actor** (a separate JS process taking the policy logic now in Rust: broker, grants, approvals, skill and
  extension review, surfaces), and a **thin Rust kernel** (secrets, the secret-injecting egress proxy, VFS mounts,
  process isolation, signature checks), so a bad trusted-JS update still cannot leak a secret or reach an unapproved
  host. It fits Pi Durable: the untrusted side keeps reaching the trusted side through the seams it uses today
  (storage, `ExecutionEnv`, egress, approvals); only the implementer changes from Rust to trusted JS. Open: the
  actor-to-actor API; how a trusted-actor update is signed and approved (owner key, diff on a trusted screen, never
  installable by the agent); whether Chord's workers/links run on QuickJS; Flutter screens still need an APK
  (A2UI surfaces and extension UI slots are the runtime path).
- **Several AI providers.** Keys for more than one provider; choose the provider and model per conversation (v1 stays
  one provider, spec OD-30).
- **Per-message actions** like Pi coding agent's: fork from a message, copy, retry (delete waits for upstream
  conversation deletion).
- **Voice input.** A built-in voice button that transcribes and sends, like the Claude app, preferably with an
  on-device speech-to-text model.
- **Projects.** Group conversations into projects with shared instructions/context and shared attachments used by
  every conversation in the project.
- **Scheduling tool.** The agent schedules work for later or on a recurring basis and is woken to do it (phone alarms
  could be a device provider too).
- **Agent roles.** Named agents: a prompt plus a fixed set of tools and permissions (e.g. a read-only code reviewer, a
  scheduling agent with calendar access), used to start conversations or as subagents of the main agent. Check prior
  art in other apps first.

## Ideas to discuss (owner, 2026-12-03 app test)

- **A surface pane per conversation.** Some surfaces stay inline in the conversation. Others live in a separate
  pane that belongs to the conversation, where the owner and the agent iterate on them in place, like "artifacts" in
  other apps (the owner dislikes that name). In the pane the owner can pin and rearrange surfaces: a small
  interactive dashboard per conversation, alongside the global Home. This comes from the awkwardness of today's
  flow, where updating an unpinned surface redraws it at the bottom and marks the old one "replaced below".
- **Template variables in custom instructions.** Instead of hard-coding context such as location and current time,
  expose them as template variables that the owner's custom instructions (Settings) can insert dynamically. The
  exact design is open.

## A2UI features to add (owner, 2026-12-03)

From the A2UI 0.3.0 / a2ui_core 0.10.0 upgrade survey (Task 6b of the app-test fix-ups):

- **Agent calls phone-side functions** (`RendererFunctionCalls`, a2ui.org guides/agent-integration.md). Example: the
  agent asks the phone for its locale or viewport. Needs a renderer-to-agent response path through Rust, and
  functions marked `allowedCallers: rendererOrAgent`.
- **Forms that send their whole data model to the agent** (`sendDataModel: true` with `getRendererDataModel()` /
  `a2uiRendererDataModel`, guides/client-integration.md and agent-integration.md). First check whether such
  surfaces reach the agent today.
- **Async catalog functions** (a2ui_core 0.10.0: a local catalog function may return a `Future`). Example: a
  component that looks up a file or a permission state through Rust.
- **Extension macros** (v1's Widget idea, in upstream's form). Extensions declare reusable components (e.g.
  `TaskList(...)`) built only from standard catalog components. The model sees each macro's signature and calls it
  in Express; PiDroid expands the call into standard components before storing, rebuilding history or
  `surface_apply`, so Rust and Flutter don't change. Upstream: a2ui.org guides/macros.md (`@macro`,
  `MacroExpander`) is Python-only so far; the TypeScript SDK (`@a2ui/agent` 0.3.0) has none, and upstream's
  conformance suite `conformance/agent/macros/macros.yaml` is the spec to match. Revisit when upstream ships
  TypeScript macros or an extension needs one. Note: expanded renders are larger, so fewer fit under the 128 KiB
  render-history cap. v1 reference: `origin/main` `src/agent/widgets/` (Widget, Surface, tree builder).
- **Extension-owned surfaces and tap handlers.** Let extensions send A2UI themselves, through the same path as
  `render_ui` (the same catalog, validation, caps, history rebuild and Home pins); extensions trust each other, as
  everything in the JS runtime already does (spec L335). A surface an extension sends from its own tool call sits in
  the timeline exactly like the agent's. One sent outside a tool call needs a transcript entry to anchor it (e.g. a
  Pi custom message). New work: taps on an extension's surface go to an `onAction` handler on that extension instead
  of a model turn (v1's Widget `onAction`). The handler must be replay-safe under Pi Durable and run when the
  runtime wakes, because the runtime may be suspended when the tap arrives.

## From the unmerged v1 branches (survey, 2026-12-03)

- **Agent questions.** A tool for the agent to ask the user something (choices, yes/no, text), parked on a Durable
  signal and shown in the Inbox like approvals. The spec promises "agent questions" in the Inbox (L484), but nothing
  implements them. Source: v1 `claude/a2ui-agent-docs-nwxzq`, the 2026-06-20 upstream-UI-compat spec, Part D.
- **Phase 3 (local models) lessons**, for spec §7.5:
  - the NPU path needs `<uses-native-library>` for the vendor driver (`libedgetpu_litert.so`); without it
    `Engine.initialize()` aborts the process (v1 `claude/gemma4-npu-runtime-bundle-pmgxoq`,
    `docs/architecture/local-llm.md` L522);
  - a model is ready when its file matches the SHA-256 recorded at download, not when a download record says so
    (v1 `claude/qwen3-download-state-bug-t47ajn`);
  - the agent prompt needs about 8K context; 2048 overflowed (v1 `claude/local-model-tool-output-h8lm8p`).
- **Tool views see the row's expanded state**, so a view can show a summary when collapsed and detail when open
  (v1 a2ui branch spec, Part C). Low priority.
- **Delete conversation detail:** deleting the open conversation switches to another one first (v1
  `fix/bug-triage` 8ea77ff).

## Extension UI slots (owner, 2026-12-03)

Let extensions render parts of the app outside the chat with A2UI, instead of PiDroid hard-coding them. First
example: the conversation's status line (model, context used, etc.), shipped as a built-in extension that a
third-party one can replace.

- **Inspiration, not a contract.** Pi (not Pi Durable) gives extensions `ctx.ui.setStatus`, `setWidget(key, …,
  {placement})`, `setFooter` (with a footer data feed: model, context usage), `setHeader`, `setWorkingMessage`,
  `setTitle` and the `select`/`confirm`/`input` dialogs (pi-coding-agent 1.8.0
  `dist/core/extensions/types.d.ts` L89-135). PiDroid's API for Pi Durable extensions need not match it.
- **v1 did this:** `origin/main` `src/agent/widgets/slot-runtime.ts` (`SlotRuntime.setSlot(slot, key, factory)`,
  overlay with a `done(result)` callback, per-slot `onAction`), slots `header | footer | above-chat | above-input |
  overlay | sidebar` (`src/pi-rpc/types.ts` L307), design and plan
  `docs/superpowers/plans/2026-06-02-extension-ui-a2ui-phase-6.md`.
- **Shape for v2:** named slots in the Flutter app (status line, above/below the composer, the working row, the
  conversation header; later the surface pane and a Settings section), each holding one A2UI surface per extension
  key, through the same catalog, validation and caps as chat surfaces. Taps go to the extension's `onAction` (see
  "Extension-owned surfaces and tap handlers"). Extensions get read-only conversation data (model, context usage)
  to fill the status line.
- **To design:** several extensions in one slot (side by side, as Pi's `setStatus` does, or last-wins with a
  Settings choice); update batching (context usage changes per token); Rust keeps each slot's last surface so it
  shows while the JS runtime is suspended, as with Home pins; a per-slot height limit.

## Binary files (owner, 2026-12-04)

- **`download(url, path)` tool.** Saves a URL's raw response bytes to `/workspace`, through the same network
  permission card as `web_fetch` (which returns text only). Today nothing can bring a binary file from the network
  into the agent's files.
- **Codemode with standard JS APIs, binary-capable (needs design).** Scripts should be able to use standard APIs
  such as `fetch` and an `fs` module, including binary data (`ArrayBuffer`/`Uint8Array`), instead of only the
  text-only `write` tool (pi-durable `dist/tools/write.js` L8-9). The owner rejected a base64 patch on `write`:
  PiDroid needs proper binary file support. Design constraints: the codemode sandbox holds zero capabilities today
  (spec §7.8, ocap by construction), so `fetch` and `fs` inside a script must be host functions Rust installs and
  gates with the same capabilities, grants and cards as the agent's own calls; secrets never enter the sandbox;
  check upstream pi-codemode first for an API to follow. Until then a binary file reaches a draft only through
  `edit_extension` or a user-imported skill (Phase 2d ruling).

## Engineering backlog after Phase 6b (2026-12-11)

- **6b deferred review minors:** section 5 and the final review's deferred list in the
  [6b rulings](../plans/2026-12-11-pidroid-v2-phase6b-device-sources-calendar-rulings.md); also its "Next after 6b"
  item 4 (MCP and `web_fetch` single-line outputs over the generic cut).
- **Hidden order dependencies among the `ui` journeys** (6b rulings, item 5 under owner questions): make them explicit,
  then shard `ui` across emulators.
- **Flaky tests** (timeouts under full-suite load; each passes alone in under 2 s): `anytype`
  `lifecycle::collision_http_server_off` (60 s) and `adversarial_mcp` `rug_pull_asks_again` (120 s).
- **P4-H1:** an extension's `setInterval` storm has no cumulative CPU budget (architecture spec, risk table).
- **Code-mode A2UI renders (ae597a7, 8ce7c6e), review minors:** Home pins can be partly applied while the feed shows
  every render, and only the first refusal reaches the agent; a crash between applying pins and writing the feed entry
  changes Home with no surface in the feed (add to `docs/release/known-limits.md`); the nested result no longer says
  how many Home copies were updated; the pin note is appended only when `output` is an array.
- **Bug-report export (6e511d9, 930268b), review minors:** a key straddling the title cut leaves an unredacted prefix
  in the title and `conversations.jsonl`; base64 of a secret inside a larger blob (e.g. Basic `user:key`) is caught
  only at a 3-byte-aligned offset; `-dirty` is stale for unstaged edits; an Android property over 91 bytes reads as
  bionic's placeholder (use `__system_property_read_callback`); `dedup_by` leaves non-adjacent duplicate needles; a
  secret that is a common word redacts unrelated text.
- **Robolectric move (6e7e51a, 4111ef1):** the silent re-post (`fixSilentGroup`) and the `foreground()` wiring are
  proven only by the `ui` journeys; `keep_going_resumes` could move to Robolectric.

## PR garyp/pidroid#111 review comments (owner, 2026-12-12)

- **GitHub workflows:** add CI workflows like v1 had (see `.github/workflows` at tag `v1-final`).
- **`core/pidroid-core` layout:** the folder structure is repetitive; reorganize it for clarity.
- **`core/schema`:** test files and production files are mixed together; separate them.
- **`egm-review/`:** move it under `docs/`.
- **Vendored upstream material:** refresh the vendored tests, examples, sample extensions and agent docs to the
  latest versions, matching the upstream versions PiDroid depends on.
- **`scripts/` vs `runtime-js/scripts/`:** the root folder holds repo-wide shell tooling (build, test, emulator,
  release); `runtime-js/scripts` holds the JS build's Node generators and parity checks. Decide whether to keep the split
  (and document it) or merge them.
- **`CLAUDE.md` → `AGENTS.md`:** switch the agent instructions file.
