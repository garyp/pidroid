# Slash Commands Spec

**Date:** 2026-05-21
**Status:** Draft (analysis complete; no commitment to implementation date)
**Scope:** Which of pi-coding-agent's interactive-mode slash commands PiDroid should adopt, which should be skipped, and why. Establishes the rubric for evaluating future additions.

## 1. Context

pi-coding-agent's TUI (`node_modules/@earendil-works/pi-coding-agent/dist/modes/interactive/interactive-mode.js`) defines roughly 25 typed slash commands. PiDroid surfaces most agent-side functionality through UI (buttons, sheets, list rows) rather than typed text, because typing `/fork` on a phone keyboard is worse than tapping a button. The slash-command surface is therefore a deliberately small subset, chosen for cases where typing is *better* than navigating UI.

**Currently implemented** (`src/ui/slash-command-router.ts`):

- `/help` — lists known commands (built-ins + skills + extension-registered)
- `/clear` — starts a new session (semantically pi's `/new`)
- `/bash <cmd>` — PiDroid-specific shortcut
- `/skill:<name> [args]` — runs a registered skill template
- Pass-through dispatch for extension-registered commands

**Already covered by UI affordances** (no slash command needed):

- `/model` → `SettingsView` model picker (`cycle_model`, `get_available_models`)
- `/compact` → button bound to `compact` RPC (`src/pi-rpc/types.ts:41`)
- `/new`, `/fork`, `/clone` → session UI (`new_session`, `fork`, `clone` RPCs at `types.ts:31-37`)
- `/export` → `SessionsView` (`export_session_jsonl`, `export_html`)
- `/login`, `/logout` → `SettingsView` OAuth provider rows
- `/session`, `/name` → session list + rename (`set_session_name`)

## 2. Decision Rubric

A slash command earns its place in PiDroid if and only if **at least one** of these holds:

1. **Faster than UI on a touchscreen.** The command does something the user does often, and tapping through UI is meaningfully slower (e.g., copying the last message).
2. **No good UI affordance exists.** The action is naturally text-driven and doesn't fit a button/sheet (e.g., importing a file path).
3. **Composable.** The command takes an argument that the user types anyway, so a slash prefix is the natural form (e.g., `/bash`, `/skill:`).
4. **Diagnostic / developer escape hatch.** Useful for debugging or extension authoring where a UI route would clutter the main app (e.g., `/debug`, `/reload`).

A command is **rejected** if any of these apply:

- It maps cleanly to a UI affordance the user is likely to reach for anyway (`/settings`, `/model`).
- It depends on an input modality PiDroid doesn't have (`/hotkeys` assumes a physical keyboard).
- Android's system-level UX already handles it (`/quit` → back button / app switcher; `/resume` → app boot resumes last session).
- It is an easter egg or pi-TUI-specific cosmetic (`/arminsayshi`, `/dementedelves`, `/changelog` referring to pi's TUI features that PiDroid reimplements).

## 3. Per-Command Verdicts

### 3.1 Implement (Tier 1)

| Command | Why it earns a slot |
|---|---|
| **`/copy`** | Copies the last assistant message to clipboard. Selecting and copying text on a phone is fiddly; this is materially faster than the manual gesture. Pure client-side; no new Pi RPC needed. |
| **`/share`** | Exports the conversation (reusing `export_session_jsonl` / `export_html` at `src/pi-rpc/types.ts:51-53`) and hands the file to Android's share sheet. The share-sheet integration is one of the rare cases where mobile is *better* than the TUI — Slack/email/gist apps wire up for free. |
| **`/import`** | Symmetric with the already-implemented `/export`. Backup/restore matters disproportionately on a phone (devices get lost, factory-resets happen). Requires a new `import_session_jsonl` RPC; `SessionManager` already has the underlying read. |
| **`/debug`** | Slash alias for `DiagnosticsView`. Useful when constructing bug reports (URL/path to share, version strings, recent errors). Reuses existing diagnostics surface; no new infrastructure. |

### 3.2 Consider (Tier 2)

| Command | Why it might earn a slot |
|---|---|
| **`/reload`** | Re-runs `OPFSResourceLoader.loadExtensionsAsync()` so extension developers iterating on a bundle don't have to restart the app/worker. Niche but cheap — single RPC + a button-equivalent action. Justifies inclusion only once self-modification / extension authoring on-device becomes a real workflow (phase 9+). |
| **`/scoped-models`** | Per-project model overrides. `SettingsManager` plumbing exists (global/project scopes are already primed for OPFS access). Slash command is plausible because the natural use is "set the model for this cwd to X" — a one-liner. Could equally be a Settings UI panel; defer until the broader "project-scoped settings" UX is designed. |

### 3.3 Reject

| Command | Why not |
|---|---|
| `/hotkeys` | Assumes a physical keyboard. Soft keyboards don't have stable bindings PiDroid could document. |
| `/quit` | Android handles app lifecycle (back gesture, recent-apps swipe). A slash command duplicates platform UX. |
| `/resume` | App boot already resumes the most recent session for the cwd. No additional surface needed. |
| `/tree` | The file tree is already reachable via the `ls`/`find` tools the agent runs; rendering a full tree on a phone screen is low-value. |
| `/settings` | UI navigation already opens `SettingsView`. The slash command is strictly redundant. |
| `/changelog` | pi's CHANGELOG describes pi-coding-agent's TUI features. Most don't apply to PiDroid (which reimplements the UI). A PiDroid-specific changelog is a separate, future concern — likely a Settings panel, not a slash command. |
| `/arminsayshi`, `/dementedelves` | pi-TUI easter eggs. Skip. |

### 3.4 Already covered (do not re-implement as slash)

The following are pi TUI commands that PiDroid intentionally surfaces as UI:

- `/model`, `/compact`, `/new`, `/fork`, `/clone`, `/export`, `/login`, `/logout`, `/session`, `/name`

Adding slash aliases for these would duplicate UI without paying for itself. If user research later shows heavy keyboard users want them, revisit individually under the same rubric (sections 2.1 and 2.2 — composability and speed).

## 4. Recommended Phasing

**Phase A — Tier 1, no new RPCs:**

- `/copy` — client-side only.
- `/debug` — opens existing `DiagnosticsView`.

These are pure UI plumbing in `src/ui/slash-command-router.ts` and `src/ui/ChatView.tsx`; no worker / Rust changes.

**Phase B — Tier 1, new RPCs and platform integration:**

- `/share` — requires Tauri share-intent plumbing (a Rust command that hands a file URI to Android's `ACTION_SEND`). Reuses existing export RPCs.
- `/import` — requires a new `import_session_jsonl` Pi RPC backed by `SessionManager`.

**Phase C — Tier 2 (deferred):**

- `/reload`, `/scoped-models` — implement when the surrounding feature (on-device extension authoring; project-scoped settings UX) is being built. Do not implement standalone.

## 5. Out of Scope

- **Self-update of pi-coding-agent itself** via a slash command (e.g., `/update`). pi's `pi update` is an npm-process operation and has no mobile analogue; updates to PiDroid ship via app stores per the design spec (`docs/superpowers/specs/2026-05-16-pidroid-design.md:414`). Updating *extensions* dynamically is in scope for the extension subsystem, not for slash commands.
- **Slash commands for tool invocation** (`/read`, `/write`, etc.). Tools are agent-invoked, not user-invoked.
- **Multi-character chord bindings or custom user aliases.** Could be added later if a user-extensible "command alias" map becomes a feature; not in this spec.

## 6. Open Questions

1. **Share intent file lifetime.** Android's `ACTION_SEND` needs a `content://` URI the receiving app can read. If PiDroid uses an OPFS-only path, we need a `FileProvider` (or equivalent through a Tauri plugin) to expose the exported file briefly. Whose responsibility is the cleanup of the shared file?
2. **`/import` source.** Is the input a file picker (Android `ACTION_GET_CONTENT`) or a pasted JSONL blob? File picker is more useful, but adds a permission/UX wrinkle. Spec assumes file picker; revisit during phase B.
3. **`/debug` payload.** `DiagnosticsView` currently surfaces runtime diagnostics. For bug reports, do we also want a one-tap "copy diagnostic blob" — i.e., should `/debug` overlap with a future "share diagnostics" feature?
4. **Discoverability.** With `/help` listing all registered commands, do Tier-1 additions need any further surfacing (tooltip, first-run hint), or is the `SlashCommandDropdown` autocomplete enough?

## 7. References

- Router and dispatch: `src/ui/slash-command-router.ts`, `src/ui/ChatView.tsx`
- Pi RPC command list: `src/pi-rpc/types.ts:18-96`
- pi TUI command source: `node_modules/@earendil-works/pi-coding-agent/dist/modes/interactive/interactive-mode.js` (lines ~1949–2066)
- Existing UI surfaces for already-covered commands: `src/ui/SettingsView.tsx`, `src/ui/SessionsView.tsx`
- Design spec (update story): `docs/superpowers/specs/2026-05-16-pidroid-design.md:414`
