# PiDroid v2 Phase 2c (Codemode): Rulings

Plan: `2026-12-02-pidroid-v2-phase2c-codemode.md`. Commits 79754f3..dfa5437. Per-task reviews, a final whole-plan
review and one fix wave are all approved.

## Owner decisions (binding)

The owner's answers 1–9 are recorded in the plan's Owner questions. In short:

1. Built-in extensions are built exactly like external extensions; `web_fetch` is not special.
2. A script waiting on a card fully pauses.
3. Scripts see UTC.
4. Extensions use plain `fetch`, and the core shows the cards.
5. PiDroid's own machinery keeps private access; only tool extensions must be buildable by anyone.
6. A call that is not safe to rerun fails "interrupted" after a stop; read-only tools are marked rerun-safe.
7. An ask the install card did not list is allowed, and the card decides.
8. Web requests must pass the call's `signal`.
9. Codemode runs in a separate killable process.

Later, during the phase: codemode `models.*` is turned on now, so new providers reach scripts with no codemode
change (Task 5m).

## Controller rulings (each with its cost if wrong)

1. **Preflight (18 findings, F1–F18):** adopted as written. They fix plan defects: ordering, missing files, a
   vacuous `isParked`, upstream's exhausted flag, and `pinned_ip` on rerun. Cost: a task re-scope caught at review.
2. **Task 1b:** no warm child process, and a compute-time-only limit (waits on cards never count). Cost: cold-start
   latency; Task 11 measured spawn at 104–111 ms on the emulator.
3. **Task 1b C1/I1:** raise the wire frame cap to cover the caps, rather than lowering the store cap. Cost: a larger
   maximum frame in memory (about 19 MiB).
4. **Task 2 M1:** Stop kills a computing child at once, through a direct Rust host call wired to the tool call's
   abort signal, not through the exchange. Cost: one small host call.
5. **Task 2 M6:** Task 3 imports `createSandbox` from `runtime-js/src/codemode-remote.ts`, not from the built-in,
   to keep the built-ins check. Cost: none.
6. **Task 5 M2:** a hop deny says who decided: `Denied by the user: …` for a user deny, `Blocked by a permission
   setting` for a deny grant, `Not allowed: …` otherwise. Cost: a string change.
7. **Task 5m:** the plan's Task 10 keeps the `## Models` section of `codemode.md`. A second provider's Rust work goes
   to Known gaps. Cost: a docs edit.
8. **Task 6:** a slot is parked when it is blocked or has at least one live child, and every live child waits.
   This replaces F6's literal rule, which would report parked while a nested call runs. Cost: a one-line revert.
9. **Task 11 I2:** suspend at once when the run waits only on the user with no UI attached, and finish
   `Agent::close` before the service stops (the 30 s window is dropped). Reason: owner answer 2, and Android's
   cached-apps freezer (about 10 s) made the 30 s window unreachable on a real device. Cost: extra close and reopen
   churn when an answer comes within seconds from the notification.
10. **Task 11 J9:** `attachments_pick_and_send` failed the same way at BASE, so it was out of Task 11's scope and is
    tracked separately. It later passed in a 34-of-34 run. Cost: a real J9 regression hidden behind the flake.
11. **Final review M4:** parked. Two scripts waiting on cards can hold both VM slots. The Known-gaps text is
    accurate, but there is no model-facing sentence in `codemode.md` Limits, and the admission error is unchanged,
    because its wording is product copy. Cost: the model may retry codemode blindly while both slots are parked.

## Open for the owner

- **Pixel checklist item 37** (the Phase 2 entry criterion on the Pixel 10 Pro), run without any keep-alive.
- **The admission error wording** when both codemode slots are busy (M4 above).
- **J9 flakiness** on the API 36 emulator image.
- **The residual restart windows** in the plan's Known gaps: a kill while a UI is attached, while a call is in
  flight, or while a call that is not safe to rerun waits; and a panic mid-close.

## Parked minors

Per the final review's triage, these stay parked:

- **Task 1b N1:** a loose test assertion.
- **Task 2:**
  - the upstream reorder-transport case is not ported;
  - the memory half of the caps case is vacuous on desktop;
  - no test checks that discarding the runtime kills its children;
  - Stop kills synchronously on the JS thread (measured at 4–5 ms);
  - Nits N1 and N2.
- **Task 3:** Nits N4 and N5; the image MIME allow-list is hand-copied (in Known gaps).
- **Task 4:**
  - R1: `abandon` against a sibling host call that is about to wait (fails closed);
  - R2: abort-id aliasing (unreachable).
- **Task 5:** M4 (no red-run evidence) and N1 (test comment order).
- **Task 5m:**
  - the Stop test doesn't observe the provider's connection close;
  - the test provider borrows the origin;
  - an oversized `generateImages` reply ends the run (in Known gaps).
- **Task 6:**
  - M2: in-sandbox activity is invisible to the waiting rule. Since Task 11, a script still computing after an
    unawaited nested park is likelier to be closed mid-compute; replay keeps it correct, at some wasted compute.
  - M4: files outside the brief's list.
- **Task 7:**
  - Minor 6, superseded by ruling 9;
  - Minor 8: no discriminating test for the answer-ordering fix.
- **Task 8:** the `callSummary` fallback is unbounded in JS (Rust re-caps it).
- **Task 9:**
  - the `status()` 200 ms check is weak;
  - the plan's timings can't be reproduced from the output;
  - two tests depend on host speed (they fail loudly).
- **Task 10:** Minors 3 and 4; the negative doc test is narrow.
- **Task 11:**
  - Review Minors 1–10. Tighten Minor 1 (the isolation test accepts any error) to `EACCES`/`ENOENT` the next time
    that file is touched.
  - The `Failed` OFF-plan bound is looser than the report stated.
- **Final fix wave:**
  - `report_failures` can carry over between decisions;
  - a call on a suspended agent with no UI pays a full reopen (about 0.8 s);
  - a reopen does not reapply the awake cap's scheduling pause (a pre-existing path through `answer_approval`).
