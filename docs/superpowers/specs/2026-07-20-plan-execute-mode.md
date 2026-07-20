# Plan/Execute Mode Spec (Dynamic Tool Loading Adoption)

**Date:** 2026-07-20
**Status:** Approved (brainstorming complete)
**Scope:** Adopt Pi's dynamic (mid-run) tool-loading capability by shipping a **plan/execute mode** in PiDroid: in *plan* mode the agent cannot mutate state (write/edit/javascript disabled); in *execute* mode those tools are restored. Requires the mode extension + persistence + a mobile toggle surface + RPC. Depends on being on `0.80.10` (see the Pi migration spec) — `setActiveTools` mid-run is a `0.80.7`+ capability.

## 1. Motivation

Dynamic tool loading lets an extension change the active tool set during a run, taking effect before the next provider request (and, on Anthropic 4.5+/GPT-5.4+, cache-friendly for *additive* changes). The canonical use is a **plan/execute mode**: let the agent think, read, and propose a plan without any risk of it writing files or running code, then flip to execute. This is a high-value safety/UX feature on mobile, where an accidental destructive action is costly.

## 2. Feasibility (confirmed against `0.80.10`)

- Upstream `ExtensionAPI` exposes `getActiveTools(): string[]`, `setActiveTools(names: string[]): void`, `getAllTools(): ToolInfo[]`, `registerTool(...)`. `setActiveTools` rebuilds the active set **and the system prompt** before the next provider request.
- A first-party template exists: `examples/extensions/plan-mode/index.ts` (snapshots active tools, drops `["edit","write"]`, restores them).
- **PiDroid needs no plumbing for the raw capability.** Its extension host (`src/agent/extension-host.ts` `wrapPiForExtension`) passes these methods through unfiltered; the Rust approval gate (`src/agent/gate-tool-def.ts`) preserves tool `name`s; `noTools:"builtin" + customTools` is compatible. PiDroid's tools are addressable by name: `read`, `write`, `edit`, `grep`, `find`, `ls`, `javascript`.

What makes this a *feature* (not a one-liner) are the two PiDroid-specific pieces in §4.

## 3. Behavior

- **Modes:** `plan` and `execute` (default `execute`, preserving current behavior). A session is always in exactly one mode.
- **Plan mode disables the write-capable set:** `["write", "edit", "javascript"]`. `read`/`grep`/`find`/`ls` stay active. (Bash/subprocess tools, if/when present, join the disabled set.)
- **Execute mode** restores the pre-plan active set (snapshot/restore, per the upstream example — do not hardcode the restored set, to stay correct if the tool roster changes).
- Switching mode takes effect on the next model request within the same run.

## 4. Design

### 4.1 The extension (`src/extensions-default/plan-execute.ts`)
A built-in factory `planExecuteFactory(pi: ExtensionAPI)` registered in the `OPFSResourceLoader` list in `src/agent/worker.ts` (alongside `mobile-defaults`, `todo`, …).
- Holds current mode + a snapshot of the active set captured when entering plan mode.
- Enter plan: `snapshot = pi.getActiveTools(); pi.setActiveTools(snapshot.filter(t => !PLAN_DISABLED.has(t)))`.
- Exit plan: `pi.setActiveTools(snapshot)`.
- `PLAN_DISABLED = new Set(["write","edit","javascript"])`.

### 4.2 Persistence across worker restart (must-have)
PiDroid's worker can be re-hosted by the Android foreground service; without persistence the mode silently resets mid-task. Mirror the upstream example: persist mode via `pi.appendEntry("plan-execute-mode", { mode })` and restore on `session_start` (re-apply `setActiveTools` for the saved mode). This is the single most important PiDroid-specific requirement — a worker-restart gap here is exactly the bug shape AGENTS.md calls out.

### 4.3 Mobile toggle surface (replaces the TUI toggle)
The upstream example drives toggling through TUI commands/shortcuts/`ctx.ui.select`, none of which exist in PiDroid (it overrides `pi.ui` with A2UI and has no TUI). PiDroid needs a native surface:
- **UI control:** a mode toggle/indicator in `ChatView` (e.g. near the composer) showing current mode and switching it. Visually distinct in plan mode so the user always knows mutations are blocked.
- **RPC:** a `set_agent_mode` command (`{ mode: "plan" | "execute" }`) + a `agent_mode_changed` event so the UI reflects mode changes that originate anywhere (user toggle, session restore, or a future agent-initiated switch). Add matching `client.ts` methods and wire types in `src/pi-rpc/types.ts`.
- The RPC handler drives the extension's enter/exit (via a small internal channel or by having the extension subscribe to a mode-change signal). Keep the extension as the single source of truth for the active-tool manipulation; the RPC/UI just request a mode.
- **Optional:** a `/plan` and `/execute` slash command mapping to the same RPC, per PiDroid's slash-command architecture (`docs/architecture/slash-commands.md`).

### 4.4 Prompt-cache behavior (note, not a blocker)
Disabling tools (plan→ entering) is a **non-additive** change → fallback path re-sends the full active list, which may invalidate the provider's cached prefix. Re-enabling for execute, done as pure addition (restore snapshot), gets deferred/cache-friendly loading on supported models. Acceptable; document it so the cost is understood.

## 5. Test matrix

Android is **mandatory** (worker + extension + `pi-rpc-server` changes).

- **Unit:** the extension's enter/exit logic (snapshot/restore; disabled set filtered correctly; idempotent re-entry); the `set_agent_mode` handler.
- **Playwright E2E:** toggle to plan mode in the UI; assert the write-capable tools are inactive (e.g. via the test seam / `getActiveTools` exposure) and a write attempt is blocked; toggle to execute and assert they're restored; assert the mode indicator reflects state and `agent_mode_changed` fires. **Required.**
- **Android emulator:** the full toggle on-device, and the real `setActiveTools` mid-run effect. **Required.**
- **Journey (`tests/e2e/*-journey.spec.ts`):** enter plan mode → **restart the worker (foreground-service re-host)** → mode is still plan and write tools still disabled. This is the acceptance criterion; write it first.

## 6. Risks & open questions

- **Extension ↔ RPC coupling:** the cleanest way for the `set_agent_mode` RPC handler to reach the extension's tool manipulation (shared signal vs. the extension registering an RPC-visible command). Resolve in implementation; keep the extension authoritative over `setActiveTools`.
- **Agent self-switching:** whether the agent itself should be able to request execute mode (e.g. after presenting a plan). Out of scope for v1 (user-driven only), but the `agent_mode_changed` event leaves room for it.
- **Tool roster drift:** always snapshot/restore rather than hardcode the restored set.
- **Interaction with the approval gate:** in plan mode the write tools are inactive so the gate never fires; in execute mode the gate fires normally — orthogonal, but assert both in tests.
