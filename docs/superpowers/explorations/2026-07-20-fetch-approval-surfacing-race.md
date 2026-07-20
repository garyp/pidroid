# Known issue: guest-fetch approval sheet occasionally fails to surface (pre-existing race)

**Date:** 2026-07-20
**Status:** Characterized, not root-caused. Pre-existing — NOT introduced by the binary bridge (`2026-07-18-binary-bridge-fs-fetch-design.md`); reproduced on the pre-branch base64 transport.
**Symptom owner:** the shared platform-approval surfacing path (Phase 2B's `net_fetch` per-origin gate), not the transport underneath it.

## Symptom

On a guest `fetch()` whose origin needs approval, the per-origin "Permission
required" sheet intermittently never appears. The guest fetch then never
settles, so the `javascript` tool call wedges at "pending" until the run's
watchdog kills it. Observed as a flake in
`tests/e2e/javascript-fetch-journey.spec.ts`'s grant journey ("grant session
on first fetch…").

This is a genuine hang, **not slowness**: across ~500 instrumented runs the
net-sheet surfacing latency measured 100–348 ms against the spec's 15 s
budget. Bumping timeouts is the wrong fix.

## Reproduction profile

- **Isolated runs:** ~1/1000. `--repeat-each 30/45/55` batches have run fully
  green on the same tree that failed minutes earlier.
- **Full-suite context:** much more frequent — it fired in 3 of 4 consecutive
  full Playwright suite runs (~200 specs, `workers: 1`) during the binary
  bridge work, always in this one spec, always the grant journey.
- **Pre-existing:** reproduced with the pre-binary-bridge (base64) transport
  checked out, ruling out the envelope/bytes work as the cause.
- **Observer effect:** the window is razor-thin. Every instrumentation attempt
  — including a single main-thread array push in the suspected path — made it
  vanish. Three synthetic repros targeting suspect mechanisms (real-timer
  host-call delay, macrotask-based worker relay, the real `withApproval`
  grant-retry flow) all passed hundreds of iterations.

## The path under suspicion

The message chain for a first-origin guest fetch:

```
tool gate grant → guest program runs → guest fetch() → js_host_call (engine→agent worker)
  → withApproval(net-host-api invoke) → NeedsApproval rejection
  → requestUI("request_platform_approval") (agent worker → Pi RPC → main thread)
  → ApprovalSheet renders  ← the step that intermittently never happens
```

The failing trace showed the tool call stuck pending with no second dialog
ever mounted; console/pageerror channels were clean. Somewhere between the
`NeedsApproval` rejection and the sheet mount, one message is lost or a
handler observes stale state — under conditions that suite-length load makes
more likely.

## Ruled out

- `src/pi-rpc/client.ts` unbuffered `uiHandler` drop (handler provably stable
  through the journey in inspection and probes).
- The binary-envelope/response-body code (hang occurs before any response
  exists; also predates that code).
- Spec-side selector races and too-tight timeouts (latency data above).
- The QuickJS host-call bridge's dispose/pump ordering (hardened during the
  branch anyway; failure reproduced before and after).

## Recommended next step

Zero-perturbation tracing: a preallocated `SharedArrayBuffer` ring written
with `Atomics.store` at each hop of the chain above (ids only, no
allocation, no postMessage), dumped only when the spec detects the wedge —
run under transient CPU contention to widen the window. Conventional logging
demonstrably masks the race.

## Workaround / test policy

Until fixed: if the grant-journey spec fails in a full-suite run, re-run it
in isolation; green on re-run means this race, not a regression. A user hit
by it sees one wedged tool call; the next attempt re-prompts normally
(approval state is unaffected — the `ApprovalStore` never received the
request).
