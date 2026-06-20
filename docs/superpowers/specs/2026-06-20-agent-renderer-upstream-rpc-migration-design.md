# Agent↔Renderer over Upstream RPC: Transport Seam + A2UI Protocol Extension

**Status:** Proposed. Ready for review. **Intended to be implemented before** the
A2UI feature work in
[`2026-06-20-upstream-ui-compat-and-tui-patterns-design.md`](2026-06-20-upstream-ui-compat-and-tui-patterns-design.md).

**Date:** 2026-06-20

**Author context:** Splits the protocol direction out of the feature spec (review
Q5). The goal is to make the **agent worker and renderer fully independent** — a
future renderer could be Flutter, not JS — and to put the agent worker on a path to
becoming a **standalone Pi-based library** that other apps embed (the app supplies
the renderer + the LLM; the library supplies the agentic harness). Upstream Pi's RPC
mode is designed for exactly this, so we align with it and extend it for A2UI rather
than maintaining a divorced custom protocol.

---

## Goals

1. Drive the agent over upstream Pi's RPC **handler logic**, decoupled from its
   stdio transport, so PiDroid can carry it over `MessageChannel` (browser/desktop)
   and Tauri IPC (Android).
2. Extend the RPC protocol with **A2UI**, additively, so existing agent/dialog
   messages stay compatible.
3. Keep the renderer **language-agnostic** (it only draws A2UI + handles the
   text-dialog sub-protocol), enabling a non-JS renderer.
4. Move toward extracting the agent worker as a **standalone library**
   (`AgentSessionRuntime` + an RPC server + the A2UI renderer registry), with no
   assumptions about a specific renderer.

## Non-goals

- Implementing the A2UI feature work (widgets, tool renderers, `expanded`, patterns)
  — that is the companion spec; this one delivers the protocol it rides on.
- Changing the **agent-worker ↔ tool-pool** protocol. That is a separate internal
  concern (it transfers `MessagePort`s, etc.) and does **not** need to use this RPC
  protocol. Out of scope here.

---

## Background: what upstream gives us

`runRpcMode(runtimeHost: AgentSessionRuntime): Promise<never>`
(`dist/modes/rpc/rpc-mode.js`) drives **the exact object PiDroid already embeds** in
its worker — an `AgentSessionRuntime` — and contains the full loop:

- `handleCommand(command)` — `prompt`/`steer`/`follow_up`/`abort`, model/thinking,
  session (`new_session`/`fork`/`switch_session`/…), `bash`, `get_state`/
  `get_messages`, `get_commands`.
- `session.subscribe(event => output(event))` — streams `agent_*`, `turn_*`,
  `message_*`, `tool_execution_*`, `queue_update`, `compaction_*`, retry events.
- `createExtensionUIContext()` — the dialog request/response sub-protocol
  (`extension_ui_request`/`extension_ui_response`) for `select`/`confirm`/`input`/
  `editor`/`notify`/`setStatus`/`setWidget`(string[])/`setTitle`, including
  `timeout` with auto-resolve.

The **only** hard coupling is the transport: `attachJsonlLineReader(stdin, …)` +
`writeRawStdout(serializeJsonLine(obj))`, plus stdio signal handlers. The handler
logic itself is reusable.

What it lacks: **A2UI** (upstream has none) and rich, non-text UI. Its UI
sub-protocol is real out-of-process UI — just limited to text/scalar primitives.

PiDroid today instead has a bespoke `MessageChannel` protocol (`src/pi-rpc/types.ts`)
that re-models agent control + dialogs + A2UI surface ops. This spec converges it
onto upstream's shapes + an A2UI extension.

---

## Part 1 — Transport seam

Decouple the loop from stdio at the **message** level (not the byte level), so
different transports choose their own framing:

```ts
interface RpcTransport {
  send(message: object): void;                 // one protocol message out
  onMessage(handler: (message: object) => void): void; // one protocol message in
  close?(): void;
}
```

- **stdio transport (upstream default):** `send` = `writeRawStdout(serializeJsonLine
  (msg))`; `onMessage` = `attachJsonlLineReader(stdin, line => handler(JSON.parse
  (line)))`. Identical wire behavior to today's RPC mode.
- **PiDroid MessageChannel transport (browser/desktop):** `send` = `port.postMessage
  (msg)`; `onMessage` = `port.onmessage = e => handler(e.data)`. Uses **structured
  clone** — no stringify/newline framing needed. Same message *shapes* as stdio, so
  the protocol is identical; only framing differs.
- **PiDroid Tauri transport (Android):** `send`/`onMessage` over `agent_send`/
  `agent_recv` IPC (existing worker-host plumbing).

**Preferred path: upstream change.** Refactor `runRpcMode` to accept an
`RpcTransport` (or extract an exported `RpcServer` class that takes
`{ runtime, transport }`), with the stdio wiring as the default. This is a clean,
generally useful contribution (headless embedding over any transport) and keeps
PiDroid on upstream rather than a fork. **Interim:** a thin PiDroid module that
reproduces the `runRpcMode` loop against `RpcTransport` until the upstream seam
lands. Track the upstream PR explicitly; isolate the interim copy so swapping to the
upstream seam is a one-file change.

> Note on structured clone: carrying objects directly over `MessageChannel` is the
> right call and does **not** conflict with protocol compatibility — JSONL vs
> structured-clone is purely a framing choice behind the seam. (Transferables like
> `MessagePort` belong to the tool-pool protocol, which is out of scope here.)

---

## Part 2 — A2UI protocol extension (additive)

Add A2UI as **new message types** in the existing envelope; leave all current agent
commands, events, and `extension_ui_request`/`extension_ui_response` untouched.

- **Agent → client (events):** `surface_create`, `surface_update_components`,
  `surface_update_data_model`, `surface_delete` — carrying the A2UI v0.9 wire ops for
  a `surfaceId`. (Maps to today's internal `surface_op`.)
- **Client → agent (commands):** `surface_action` (button taps / input commits) and
  `surface_error` (renderer validation/expression errors).
- **Forward-compatible hooks** for the feature spec: a `surface_set_options` command
  for the expand/collapse toggle (Part C there) and tool-row surfaces for tool
  renderers (Part E there) — same surface message family, anchored to a tool call.

Compatibility & negotiation:

- New `type` values only; a client that doesn't understand them ignores A2UI and
  still gets the text dialog sub-protocol — i.e. graceful degradation matches
  upstream RPC's existing behavior for unsupported UI.
- Advertise A2UI support via a **capability** in the initial handshake/`get_state`
  (e.g. `capabilities: ["a2ui/v0.9"]`) so the agent can choose A2UI vs the text
  `setWidget` fallback per client — this is the mechanism that lets a Flutter or a
  text-only client share one agent.
- Propose upstream-ward as "generalize the RPC UI sub-protocol from text primitives
  to A2UI surfaces." If upstream declines, it lives as PiDroid's additive layer over
  the (seam-decoupled) upstream loop.

---

## Part 3 — Converge `src/pi-rpc` onto upstream shapes

- **Compose, don't redeclare** (AGENTS.md): agent-control commands, event payloads,
  and dialog request/response types come from
  `@earendil-works/pi-coding-agent` (`dist/modes/rpc/rpc-types` + SDK/core types).
  A2UI surface messages are the additive PiDroid layer.
- Replace the bespoke `PiRpcCommand`/`PiRpcEvent` unions with: upstream `RpcCommand`/
  events ∪ the A2UI message family. The client (`src/pi-rpc/client.ts`) and server
  (`src/agent/pi-rpc-server.ts`) speak this combined protocol over `RpcTransport`.
- The renderer side reduces to: an A2UI drawer (already
  [`src/ui/a2ui`](../../../src/ui/a2ui)) + a small dialog handler for the text
  sub-protocol. No agent logic leaks into the renderer — the precondition for a
  non-JS renderer.

---

## Part 4 — Standalone-library trajectory (direction, not deliverable now)

Designing to the seam keeps the worker side as: `AgentSessionRuntime` + the
RPC server + the A2UI renderer registry (`registerMessageRenderer`,
`registerCompactableType`). Nothing renderer-specific. A later effort can package
this as a library where the host supplies the transport, the renderer, and the LLM
provider. Call out anything that currently assumes the PiDroid renderer so it can be
abstracted; don't build the package now.

---

## File map

| File | Action | For |
|---|---|---|
| upstream `@earendil-works/pi-coding-agent` | **Upstream PR (preferred)** | `runRpcMode`/`RpcServer` accepts an `RpcTransport`; A2UI message family as an additive protocol extension |
| `src/pi-rpc/transport.ts` | **Create** | `RpcTransport` + MessageChannel and Tauri implementations |
| `src/pi-rpc/rpc-server-local.ts` | **Create** (interim) | Local adaptation of the `runRpcMode` loop against `RpcTransport`, until the upstream seam lands; isolated for a one-swap migration |
| `src/pi-rpc/types.ts` | Modify | Compose agent/dialog types from upstream; add the additive A2UI message family + capability handshake |
| `src/pi-rpc/client.ts` | Modify | Speak the combined protocol over `RpcTransport`; route A2UI surface messages to the A2UI drawer |
| `src/agent/pi-rpc-server.ts` | Modify | Drive `AgentSessionRuntime` via the seam; emit/consume A2UI messages |
| `src/agent/worker.ts`, `src/App.tsx`, `src/lib/worker-tauri-host.ts` | Modify | Wire the chosen transport at both ends |

## Test plan (per `AGENTS.md`)

- **Unit:** transport seam round-trips messages (MessageChannel + a fake);
  agent-control commands map to `AgentSessionRuntime`; A2UI messages serialize/parse;
  capability negotiation selects A2UI vs text fallback.
- **Playwright E2E:** full session over the new protocol (prompt → stream → tool
  exec → a surface renders and a `surface_action` routes back).
- **Android emulator (mandatory):** touches `src/agent/**`, `src/pi-rpc/**`,
  `src/lib/worker-tauri-host.ts`, `src/agent/worker-tauri-proxy.ts` → run
  `npm run test:android`; verify the protocol over real Tauri IPC + `MessagePort`
  ordering. **No emulator in the authoring session; the implementing agent must run.**
- **Parity:** a fixture asserting PiDroid's emitted agent/dialog messages match
  upstream `rpc-types` shapes (drift guard).

## Open questions

1. **Upstream receptiveness / timing:** land the transport seam + A2UI extension
   upstream, or ship the interim local loop first and upstream later? Affects how
   much lives in `rpc-server-local.ts`.
2. **Capability/handshake shape:** reuse `get_state` for capability advertisement,
   or add an explicit `hello`/`init` message?
3. **Framing for Tauri IPC:** structured clone vs JSON strings over `agent_send`/
   `agent_recv` — match whatever the current worker-host plumbing already does.
4. **Event volume:** streaming token + data-model-patch events over the seam —
   confirm batching/coalescing is adequate (esp. on Android IPC).
