Status: resolved (2026-11-24). Loop ended by the project owner after round 4: accepted and proceeding to Stage 8.

# Goldfish Annotated Review Report — Stage 7, Round 4

**Target:** the design doc at `4665a31`.
**Inputs:** `critic_report_round4.md`.

**Approach (agreed in round 3):**

- Architecture-level findings get brief fixes.
- Mechanism-level findings are settled by recording them in §14.
- Formatting nits are declined.

**Churn check:** DC-4-3 is at the scope of a round-3 fix (codemode on its own thread). It is **not** churn. Reverting the fix would reintroduce the blocking problem; the fix was incomplete, because "upstream `InlineCodemodeSandbox` unchanged" is incompatible with running off-thread. The correction refines the fix rather than reverting it.

**Loop status:** the cap is 5 rounds. Round 4 is not clean, so two consecutive clean rounds are no longer possible within the cap.

## PROPOSE FIX

| Id | Findings | Fix |
|---|---|---|
| X1 | DC-4-1 | **One host-side breaker,** owned by PiDroid. It consumes Durable's `task_faulted`/`task_interrupted` reports and Android exit reasons. **Triggers:** crash-type exits, and also 3 consecutive memory-kill exits (low memory or memory limiter) attributed to the same task by the "currently executing" marker. **Action:** pause that task, disable the implicated extension if there is one, and post an Inbox item. **Reset:** user action or an app update. Lines claiming that Durable has a breaker are corrected. The `restartLimit` value stays in §14. |
| X2 | DC-4-2 | **User stop is respected.** On `REASON_USER_REQUESTED` (FGS "Stop") or a force-stop: disarm the heartbeat, mark active runs as paused, and wait until the user opens the app or resumes from the Inbox. Emulator test. |
| X3 | DC-4-3 | **Codemode option A is redefined:** upstream `RemoteCodemodeSandbox`, with a PiDroid `remote` that runs the upstream `/portable` VM core on the sandbox thread. Upstream code stays unmodified (session-side journal and fingerprint, VM core). PiDroid writes the `remote` host and the `WebAssembly` API. The table rows are corrected. |
| X4 | DC-4-4 | **Runtime failure recovery.** A heap-cap or watchdog hit that can't be cleanly attributed to one extension call discards the agent runtime and reopens the Harness from storage. Repeated hits are attributed via the marker, and suspects are disabled one at a time. This is the pass criterion for the leak and hang tests. |
| X5 | DC-4-5 | **Renderer image fetches never prompt.** They succeed only for already-granted origins; otherwise the surface shows a placeholder. Expected result of the beacon test: no egress to an ungranted origin and no prompt. |
| X6 | DC-4-6 | **Extensions waiting for a re-test stay unregistered.** For a disabled extension, the Inbox offers to abort its blocked tasks so the conversation can continue. Added to §9. |
| X7 | ST-4-1, ST-4-2, SY-4-2, SY-4-6, ST-4 nits on overlap and terms | **Provenance and §14.** Fix the §8 tags: codemode, process layout and "where the agent runs" become proposals; the SQLite choice is added to §13. The header wording becomes "proposals are listed in §13; other statements are owner decisions, sourced facts, or marked as estimates". §14 is split into **"Deferred mechanisms"** (settled in intent) and **"Open questions"**, each with an owner and a deadline. Provider terms: the project owner decides before choosing the Phase 1 provider. Durable restart counts: resolved in spike 0.1. "Left to the implementer" is merged into §14. Header terms move to §3, which also gains JNI, PKCE, R8, SoC, frb, spike, Home and Inbox. |
| X8 | SY-4-1, 3, 4, 5, DC-4 power-loss nit | **Calibrations:** <ul><li>The Flutter shell is reusable on iOS and Linux; the UI gateway allows other shells.</li><li>The memory-safety risk is "accepted until Phase 4 (before public release)".</li><li>Power loss: side-effecting built-ins are not `replay: "safe"`, and external effects carry idempotency keys where the service supports them. The residual risk is accepted.</li><li>"CI rules limit signing-key and token exposure."</li></ul> |
| X9 | Remaining DC-4 nits | <ul><li>The image limit is "4.5 MB of base64".</li><li>"PiDroid does not park outside tool calls (one approval path)".</li><li>Rust snapshots and hashes the extension draft before showing the card, then installs exactly that snapshot.</li><li>Budget overshoot by in-flight requests (up to 4) is accepted and stated.</li><li>Background local generations have a capped length, and there is a §9 row for foreground delay.</li></ul> |
| X10 | SY-4 nits | Apply the cheap calibrations: <ul><li>the derivation of the 90 s target;</li><li>split the "also" sentence;</li><li>state the approval channel once and refer back to it;</li><li>drop "deliberate", "most mature", "widest", "lower momentum", "equivalent";</li><li>restate the Stronghold evidence precisely;</li><li>"has on-device LiteRT support";</li><li>state the eval configuration;</li><li>name all three genui replacement packages;</li><li>the `USE_EXACT_ALARM` wording;</li><li>separate the W^X definition from the file-execution rule;</li><li>explain the tolerance (sampling error on n=100);</li><li>impersonal voice;</li><li>reconcile the OD-16 wording.</li></ul> |
| X11 | ST-4 diagram nit | Re-align the JNI arrow. |

## DECLINE (Nits, recorded)

- **ST-4 subsection numbering, mixed sub-heading layouts, gate formats, §9 grouping, and rationale links from §13.** Formatting only; it doesn't affect a reader's understanding.

## Traceability

| Theme | Findings |
|---|---|
| X1–X6 | DC-4-1 to DC-4-6 |
| X7 | ST-4-1, ST-4-2, SY-4-2, SY-4-6, ST-4 overlap/terms nits |
| X8 | SY-4-1, SY-4-3, SY-4-4, SY-4-5, DC-4 power-loss nit |
| X9 | DC-4 nits |
| X10 | SY-4 nits |
| X11 | ST-4 diagram nit |
| DECLINE | ST-4 formatting nits |

---

## Resolution decisions

- **Simplified by the owner** ("keep things simple"):
  - **X1 → crash loops:** Durable's `restartLimit` only (moderate, e.g. 10), counting every process death and runtime restart. Faulted tasks appear in the Inbox with Retry. No exit-reason classifier, execution marker or custom breaker.
  - **X4 → runtime overrun:** always discard the runtime and reopen from storage, with no attribution.
- **X2 (user Stop check):** kept at the owner's request.
- **X3, X5–X11:** applied as proposed.

**Loop outcome:** five rounds' cap not reached. After round 4 the owner accepted the document as converging (corrections shrinking to mechanism level) and chose to proceed to Stage 8.
