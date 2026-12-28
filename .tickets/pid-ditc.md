---
id: pid-ditc
status: open
deps: []
links: [pid-dkf3, pid-i1eq]
created: 2026-12-28T14:40:39Z
type: bug
priority: 3
tags: [core, runtime-js, review]
---
# Wait for the model list on the remaining ways a run goes on

From the review of PR 351 (pid-dkf3). Durable ends a run no_model when its provider's fetched model list is not there, so PiDroid waits before it starts or wakes one (runtime-js/src/model-wait.ts). These ways still do not wait, and matter only when the list was never stored and every fetch of the start failed (about 35 s):

- A generation that wakes from a long sleep (a retry or a deferred poll more than 2 minutes away) in the same runtime: Durable's own timer wakes it, with no hook before the model lookup.
- A host call waiting on a card (a fetch in a script or tool): Broker::answer releases it in Rust before deliverApproval waits. Such a call is also stored as ready to run, so a start with only that card still waits up to 10 s when the list is missing.
- Another conversation's work after a Stop that had to restart the runtime: aborting the stopped conversation enables scheduling before awaitPendingModels (abort_stopped in core/pidroid-core/src/agent.rs).

Upstream: a hook in Pi Durable before the model lookup (generation.js prepare) would replace all of these waits.

## Acceptance Criteria

Each way waits for the list, or the ticket records why it is not worth it.

