# Decision: `javascript` tool streams console output and separates stdout/stderr/return value

**Status:** Accepted (2026-07-15)
**Builds on:** [`2026-07-14-js-tool-quickjs-wasm.md`](2026-07-14-js-tool-quickjs-wasm.md)

## Context

Phase 1 of the `javascript` tool returned a single flat `output` string — all
`console.log/warn/error` output concatenated in call order, with the program's
`return` value appended after it — delivered only when the run completed. Two
gaps surfaced in use:

1. **No live output.** A long-running program (batch edit over many files, a
   slow computation that logs progress) showed nothing until it finished. The
   `bash` tool already streams via its `onData` seam; the JS tool did not.
2. **Channels were blurred together.** stdout, stderr, and the return value
   were indistinguishable in the result — the LLM (and the UI) couldn't tell a
   warning from normal output from the computed answer.

## Decision

### Three separate channels

`JsExecResult` now carries `stdout`, `stderr`, and `returnValue` independently
(was: one `output` field):

- `console.log`/`info`/`debug` → **stdout**
- `console.warn`/`error` → **stderr** (Unix convention: both are diagnostics)
- `return <value>;` → **returnValue** (JSON-serialized, distinct from both)

Each stream is capped independently at `OUTPUT_CAP_BYTES` (64 KB) so a chatty
stdout can't starve stderr's budget. The LLM-facing tool result renders them as
labeled sections (`stdout:` / `stderr:` / `return value:`), omitting empties.

### Streaming via the existing `onUpdate` seam

pi-agent-core already threads an `onUpdate` callback into `ToolDefinition.execute`
and emits a `tool_execution_update` event when a tool calls it (agent-loop.js).
We use that seam rather than inventing a new one:

- **Engine:** a `ConsoleCapture` batches appended output and flushes it as a
  `JsOutputDelta` at most once per `STREAM_FLUSH_INTERVAL_MS` (100 ms), so a
  tight `console.log` loop can't flood the channel. Deltas carry only the newly
  appended text. The **release-sync** QuickJS variant (see the prior decision)
  posts these from inside synchronous `evalCode` — `postMessage` merely enqueues
  to the other thread, so no reentrancy.
- **Wire:** a new `js_stream` engine-worker message carries deltas; the
  authoritative full output still rides on `js_result`.
- **Manager:** accumulates deltas per pending run and hands the tool full
  snapshots via `onOutput`. Accumulated output is also **preserved when a run is
  killed** (watchdog/crash/abort) so a program that logged progress then timed
  out doesn't lose that context.
- **Tool → UI:** the tool calls `onUpdate({ content, details })` with
  `details: JavascriptToolResultDetails` (`{ stdout, stderr, returnValue?,
  streaming? }`). A new `tool_execution_update` Pi RPC event forwards the
  partial; `ChatView` updates the matching `tool_call` entry and keeps it
  expanded. `ToolCallBlock` renders each channel as its own section (each
  collapsible via `TruncatedText` when long) with a live `…` indicator.

### Errors still throw — and fold captured output into the message

Marking a tool result `isError: true` is only possible by throwing (there is no
inline flag; `createErrorToolResult` in agent-loop.js drops any `details`). So
the error path throws, and `formatErrorText` **folds the captured stdout/stderr
into the thrown message** so the model keeps what the program printed before it
failed. Correspondingly, `ChatView` clears the streamed structured fields on an
error end so the comprehensive error text (not leftover partial stdout) renders.

## Alternatives considered

- **Full snapshots on every stream message** instead of deltas — rejected: with
  the 64 KB cap a snapshot is up to 64 KB and would be resent on every flush
  (thousands of times for a long run). Deltas keep total transfer ≈ total output.
- **Streaming the return value too** — rejected: it's only known at completion,
  and callers present it as a distinct channel, not as trailing stdout.
- **A dedicated streaming RPC channel** (not `tool_execution_update`) — rejected:
  the upstream `onUpdate`/`tool_execution_update` path already exists and is
  tool-agnostic; adding a JS-specific channel would duplicate it.

## Test coverage

- Unit (engine): stdout/stderr split, independent caps, delta reconstruction,
  output preserved on throw.
- Unit (manager): delta accumulation → full snapshots, output preserved on kill.
- Unit (tool): labeled sections, structured details, streaming partials, error
  folds captured output.
- Unit (UI): `ToolCallBlock` distinct sections, streaming indicator, non-JS
  fallback.
- E2E: stdout/stderr/return-value render in distinct sections through the real
  UI + agent worker + engine worker + cross-thread host relay.
- Android (`tests/android/javascript.spec.ts`): distinct-section assertions plus
  a streaming case — **run on a real emulator when the Android toolchain is
  available** (mandatory for worker-side changes per AGENTS.md).
