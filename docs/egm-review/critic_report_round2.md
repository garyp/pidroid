# Stage 7: Critic Review — Round 2

- **Target:** the rewritten `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md` (commit `8578e16`).
- **GoldfishContext:** `docs/egm-review/context/*` plus the owner-decision record.

| Reviewer | Status | Blocker | Major | Nit |
|---|---|---|---|---|
| `egm-design` (DC-2-n) | completed | 1 | 13 | 8 |
| `egm-structural` (ST-2-n) | completed | 0 | 7 | 5 |
| `egm-style` (SY-2-n) | completed | 0 | 11 | 14 |

**Round clean?** No. It has one Blocker and many unsettled Majors.

---

## egm-design

### 🔴 Blocker

**DC-2-1: The untrusted runtime can send raw SQL to the storage facade.**

- **Lines:** L128, 187, 251, 324–328, 497.
- **Problem:** Nothing blocks `ATTACH` of `policy.db`, `VACUUM INTO`, unsafe pragmas, or `load_extension`. The same applies across namespaces in `ext/*.db`. This breaks the claim that the runtime cannot write `policy.db`.

### 🟡 Major

- **DC-2-2: "Bound to exact arguments" can't be enforced by Rust.**
  - **Lines:** L250, 280–289, 293, 673.
  - **Problem:** Tool arguments, declared capabilities and `beforeTool` all live in the runtime. Rust only sees later host calls.
- **DC-2-3: Core-only install and pins aren't security against a compromised runtime.**
  - **Lines:** L225, 251, 274–278, 447, 642.
  - **Problem:** The runtime can `eval` code and register it directly in Durable's registry.
- **DC-2-4: Where a placeholder may appear in a request isn't limited.**
  - **Lines:** L308–312, 499.
  - **Problem:** If Rust substitutes placeholders in request bodies, the model can echo the real secret back into the runtime.
- **DC-2-5: Export/backup is cited as a mitigation, but is underspecified.**
  - **Lines:** L252, 342, 496–497, 505.
  - **Problem:** The doc doesn't say:
    - how to restore;
    - how to take a consistent snapshot of a live WAL database;
    - whether the export is encrypted;
    - how secrets are handled.
- **DC-2-6: Durable API churn isn't contained for extensions.**
  - **Lines:** L127, 186, 407–411, 417, 489.
  - **Problem:**
    - `@pidroid/sdk` wraps `defineExtension`, so extensions take on Durable's semantics.
    - On-device extensions aren't rebuilt by CI.
    - Durable storage migrations run without a backup.
    - The "another harness" swappability claim doesn't hold for extensions.
- **DC-2-7: Codemode is unverified and has no alternatives row.**
  - **Lines:** L130, 166, 421–425, 478, 535.
  - **Problem:**
    - No source is cited for `InlineCodemodeSandbox`.
    - A full JS `WebAssembly` API on QuickJS + wasmi is expensive.
    - No alternative is listed (a native second QuickJS runtime plus ported replay).
    - A failed WebAssembly shim shouldn't force the switch to V8.
- **DC-2-8: The 90 s resume target conflicts with Doze.**
  - **Lines:** L119, 205–210, 515.
  - **Problem:** In Doze, allow-while-idle alarms can be deferred by minutes. No test runs under Doze.
- **DC-2-9: The foreground service churns with short sleeps.**
  - **Lines:** L201–210.
  - **Problem:**
    - A task that is only sleeping isn't `active`, so the service stops and the app can be frozen.
    - No grace window is defined.
    - The wakelock cap has no value.
- **DC-2-10: No cost budgets for cloud models.**
  - **Lines:** L347–354, 332, 410, 425, §9.
  - **Problem:** Nothing handles 429 or quota errors, and there's no breaker for runaway loops.
- **DC-2-11: The Phase 4 process split's cost is unmeasured.**
  - **Lines:** L185, 260, 480, 538, 578.
  - **Problem:** SQL calls, streams and WebAssembly traffic would all cross Binder.
- **DC-2-12: The conversation tag comes from the untrusted runtime.**
  - **Lines:** L351–352, 585.
  - **Problem:** It can't carry a future enforcement decision.
- **DC-2-13: Extension tests in a WebAssembly sandbox are unverified.**
  - **Lines:** L445, 557.
  - **Problem:** Running them there needs multi-file ESM plus SDK mocks two interpreter layers down.
- **DC-2-14: Approvals from notification actions could be answered from the lock screen.**
  - **Lines:** L295, 433.

### 🟢 Nit

- **DC-2-15** (L211): the replay semantics of tool calls are misstated. Only `replay: "safe"` tools rerun after a crash.
- **DC-2-16** (L250): "cannot imitate" is false. Basic Catalog surfaces can look like an approval card.
- **DC-2-17** (L350): concurrency for cloud requests in the queue is unstated.
- **DC-2-18** (L530–540): every spike 0.1 failure leads to V8, so each criterion needs its own fallback.
- **DC-2-19** (L564–568): a 50-case set gives a confidence interval of about ±8 points.
- **DC-2-20** (L343): the reopen after `storage_failed` has no retry limit.
- **DC-2-21** (L133): the Express benchmark is the A2UI project's, not PiDroid's. 23% is the total including thinking; UI output alone is 67%.
- **DC-2-22:** OD-11 and OD-16 conflict on ordering.

---

## egm-structural

### 🟡 Major

- **ST-2-1** (L481–483): rejection reasons are missing or implied for MLC, swc and Tauri.
- **ST-2-2:** §8 has no rows for the WebAssembly codemode choice or the repository-change handoff.
- **ST-2-3:** the *(proposed)* convention is not followed in the body.
- **ST-2-4:** "core" is overloaded: the Rust core, Phases 0–2, Phase 1, the JS bundle, `core/harness`, and "core" hooks that run in the runtime.
- **ST-2-5:** the glossary is missing pi-ai, VFS, SAF, SSRF, extension pins, TCB and StrongBox.
- **ST-2-6:** OD-10 (replace the current app, no migration) is never mentioned.
- **ST-2-7:** several failure modes have no outcome:
  - there's no path if V8 also fails;
  - `storage_failed`, `task_faulted` and `task_outdated` are not in §9;
  - several mitigations are measurements, not actions.

### 🟢 Nit

- **ST-2-8:** spikes 0.2–0.4 sit in Phase 3; renumber them.
- **ST-2-9:** bold run-in labels where subheadings belong, with mixed punctuation.
- **ST-2-10:** § cross-references are linked inconsistently.
- **ST-2-11:** Appendix B uses bare URLs.
- **ST-2-12:** the date line carries review-process metadata.

---

## egm-style

### 🟡 Major

- **SY-2-1** (L128, 475): "can run without Node" goes beyond the evidence.
- **SY-2-2** (L136, 482): llama.cpp "works" and "proven tool calling" go beyond the evidence. The branch ran only on the emulator, with grammar off; Ensu has no measured results.
- **SY-2-3** (L211, 94): "tool calls are journaled" overstates crash recovery. Only `replay: "safe"` tools rerun; others return `interrupted`.
- **SY-2-4** (L207): the 60 s heartbeat is chosen by the host, not a Durable setting.
- **SY-2-5** (L250): "cannot draw, imitate or answer" overstates the guarantee.
- **SY-2-6** (L91): "agent-written code runs sandboxed" contradicts §7.3 and §7.8.
- **SY-2-7:** "core" has three meanings (same as ST-2-4).
- **SY-2-8:** the *(proposed)* convention is inconsistent (same as ST-2-3).
- **SY-2-9** (L116, 530): spike bars are worded as hard gates, but OD-18 says targets are guidelines.
- **SY-2-10** (L500): "good defaults" is empty; no default grant modes are specified.
- **SY-2-11** (L17–18): the problem statement is subjective and unquantified.

### 🟢 Nit

- **SY-2-12:** review metadata in the date line.
- **SY-2-13:** "cleaner design".
- **SY-2-14:** "well-functioning … easy to extend".
- **SY-2-15:** "sanity-check".
- **SY-2-16:** "Strong security" as a goal label.
- **SY-2-17:** "consider vendoring" with no trigger.
- **SY-2-18:** the unsourced "Express slower" write-up.
- **SY-2-19:** no Android documentation links for AICore, the memory limiter, the `dataSync` cap or the exact-alarm exemption.
- **SY-2-20:** image pass-through has limits (2000×2000 px, 4.5 MB).
- **SY-2-21:** "only providers actually used" is repeated three times, with no provider named.
- **SY-2-22:** speculative "<10 ms" clone figure.
- **SY-2-23:** "slow / acceptable" is uncalibrated.
- **SY-2-24:** "the agent picks up" is ambiguous.
- **SY-2-25:** several smaller wording points:
  - "UI is data" is never defined;
  - "the React frameworks need a server" generalizes too far;
  - option B's pros and cons are mixed together;
  - the Stronghold timing was measured on the emulator;
  - the notification listener is a "Later" feature;
  - "small parts earlier" is vague;
  - "revisit remaining risks" has no criteria.
