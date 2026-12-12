Status: resolved (2026-11-24)

# Goldfish Annotated Review Report: Stage 7, Round 3

**Target:** design doc at commit `74e4ed9`.
**Inputs:** `critic_report_round3.md`.
**Settled:** everything settled in rounds 1–2 stays settled. No round-3 finding reopens an applied fix at the same scope (no churn).

**Observation.** The doc has grown to about 900 lines. Round-3 design findings are real, but most are implementation-level mechanics, not architecture. Each fix below is kept to one or two sentences in the doc. Where a precise mechanism belongs in the implementation plan, the doc states the requirement and adds the item to a new "Open items for the implementation plan" section.

---

## PROPOSE FIX

### V1. Security mechanics Rust must actually enforce

| Finding | Fix |
|---|---|
| DC-3-1 | The renderer **loads no remote resources directly**. Images and media referenced by surfaces are fetched through Rust egress under `net:<origin>` grants, or come from VFS/`content://` URIs. Add a beacon case to the adversarial suite. |
| DC-3-3 | Rust parses token usage from provider responses in the provider adapter, falling back to a request count. The daily budget is enforced on that. The foreground/background split is advisory, like the conversation tag. |
| DC-3-4 | Grant scopes Rust enforces: **once / time-boxed (e.g. 1 h) / always**. "Per conversation" is dropped as a security scope. `db` namespaces are advisory, per OD-13. |
| DC-3-9, DC-3-8 | A capability missing at call time returns an error result naming it. A built-in `request_grant` tool parks at top level for the trusted approval, after which the model retries. Background work without a tool call creates an Inbox grant request and its task sleeps on it. Inside codemode, nested calls never park: they fail fast with the same error. |
| DC-3-10 | Generic secret binding: in trusted UI, the user adds a secret with its origin(s), header name and prefix. `pidroid:secrets` returns a placeholder handle, and Rust substitutes it per that binding. No repository change is needed per service. |
| DC-3 nits | Rust validates surface writes against the catalog schema, and a failed render stays isolated to its surface with a "reset surface" action. Add a SQLite progress handler and a per-database size quota, and derive the pragma allowlist from what Durable issues. Rewrite approval step 6 and say plainly that safety rests on step 5 (Rust grant matching). Add §9 rows for the repo-handoff token and injection into the cloud agent. Phase 1 confirms the OAuth refresh path and the provider's terms. |

### V2. Runtime health and lifecycle

| Finding | Fix |
|---|---|
| DC-3-6 | The agent runtime gets a QuickJS memory cap and a per-phase CPU budget enforced by Rust's interrupt handler. Over budget: abort the phase, fault the task, attribute it to the extension where possible, and disable after repeats. Add a hang test. |
| DC-3-7 | Codemode option A hosts the `WebAssembly` API **in the separate sandbox runtime, on its own thread**, with tool calls relayed back. New spike 0.1 gate: the agent runtime stays responsive while a script computes. |
| DC-3-11 | The Kotlin `Application` initializes the Rust core (a JNI singleton). Dart's `flutter_rust_bridge` attaches to that handle and never creates a second core. Add a test: alarm wake with no Activity. |
| DC-3-12 | Set `restartLimit` to 20 (proposed). Show restart-limit endings in Diagnostics. Revisit in Phase 3. |
| SY-3-12 | `resume()` and the foreground-service start are idempotent: the waker holds a single-flight guard. |
| DC-3 nits | Extensions resolve to the app's own Durable module instance, and the loader re-registers enabled extensions before `harness.resume()`. Accept the `synchronous=NORMAL` power-loss repeat risk explicitly (§9). |

### V3. Extensions and data

| Finding | Fix |
|---|---|
| DC-3-2 | Re-tests run against the **real bundled Durable**, with only `pidroid:*` mocked. Start-up re-tests hold back only the affected extensions; `resume()` is not blocked. Note that agent-written tests give partial assurance. |
| DC-3-5 | Export includes `/extensions` (all versions). Restore checks pins against the restored sources, and restores grants, audit and pins but not secrets. |

### V4. Structure

| Finding | Fix |
|---|---|
| ST-3-1 | Add the two missing §9 rows. |
| ST-3-2 | New §6.4 "Data flows": two numbered sequences, user turn and background wake. |
| ST-3-3 | Diagram: the downloader is drawn outside the app box, and the trusted approval channel is shown separately. |
| ST-3-4 | Add §6.3 rows for the sandbox runtime, the TS toolchain/module loader, and the approval channel. State that the approval channel is separate from the UI gateway. |
| ST-3-5, SY-3-1 | Glossary: **v1** = the foundation release, the output of Phases 0–2, used by the owner. "Fast follow" = Phase 3. |
| ST-3-6, DC-3 nit | Alternatives: codemode's rejected options (inside the agent runtime; Jetpack `JavaScriptSandbox`), with reasons. swc's reason (equivalent; oxc's smaller dependency tree). SQLite vs JSONL (JSONL keeps the whole history in memory, per the Durable README). Rebuild vs evolve (OD-1, from §1). |
| ST-3 nits | Link references. Use "Later" consistently. One sub-heading style. Caption the engine table. OD tags on all §8 headings. Glossary additions (OPFS, AVF, Doze, zRAM, GBNF, Obtainium, NPU). Map each target to its test. Title with a colon. |

### V5. Precision and calibration

| Finding | Fix |
|---|---|
| SY-3-2 | Name the two budgets differently: "in-process runtime overhead per turn" (<50 ms) and "added cross-process overhead per turn" (<100 ms). Measure the latter on device too before Phase 4 (DC-3 nit). |
| SY-3-3 | One criterion for switching codemode from A to B: A fails its gate, or the project owner decides from the recorded timing and the responsiveness gate. |
| SY-3-4, DC-3 nit | Bake-off: **pass** = at least 84 of 100 correct (90% target, minus tolerance). **When both pass:** ship both if the accuracy gap is ≤6 points; otherwise ship the better one, with the other available as an option. |
| SY-3-5 | Define W^X once, covering both file execution and JIT pages. V8's JIT is allowed in-process on Android, and the parenthetical goes. |
| SY-3-6 to SY-3-8 | Calibrate the overclaims: "no wrapper around Durable's API; PiDroid maintains `pidroid:*` and the manifest"; "both are confined to the runtime's grants"; "should make these workarounds unnecessary, subject to spike 0.1". |
| SY-3-9 | Label the QuickJS/V8 figures as estimates. |
| SY-3-10 | When concrete parameters aren't known in advance, the card shows the capability scope (an origin or path prefix) and the grant binds that scope. |
| SY-3-11, ST-3 nit | Drop the inline *(proposed)* markers. §13 becomes the only index, and gains observability. |
| SY-3 nits | Apply the calibrations, relocations and wording fixes listed in the critic report. |

### V6. New section: open items for the implementation plan

Requirements the doc now states, whose exact mechanism the plan settles:

- usage parsing per provider;
- the CPU budget values;
- the SQLite pragma allowlist;
- the shape of the `request_grant` tool;
- the codemode relay protocol;
- the `restartLimit` value.

## DECLINE (Nit)

- **DC-3 nit, body-hash binding for write approvals.** Recorded in §9 under "exfiltration via granted origins". Not fixed in v1.

## Traceability

| Theme | Findings |
|---|---|
| V1 | DC-3-1, DC-3-3, DC-3-4, DC-3-8, DC-3-9, DC-3-10, and the DC-3 nits for surfaces, SQL, step 6, the repo token and OAuth |
| V2 | DC-3-6, DC-3-7, DC-3-11, DC-3-12, SY-3-12, and the DC-3 nits for the Durable module instance and `synchronous` |
| V3 | DC-3-2, DC-3-5 |
| V4 | ST-3-1 to ST-3-6, the ST-3 nits, and the DC-3 alternatives nit |
| V5 | SY-3-2 to SY-3-11, the SY-3 nits, and the DC-3 nits for the split measurement and spike 3.1 |
| V6 | (consolidation) |
| DECLINE | DC-3 body-binding nit |

---

## Resolution decisions

The owner asked whether the process was being followed, noting that goldfish review is about understanding, not every detail. Resolution approach revised:

- Architecture-level findings are fixed briefly (V1–V5).
- Mechanism-level findings are **settled by deferral** to a new §14, "Open items for the implementation plan". In EGM terms they are recorded without a fix, so they count as settled and do not reopen in later rounds.

Settled by deferral to §14:

- DC-3-3 (usage parsing);
- DC-3-8 and DC-3-9 (`request_grant` shape);
- DC-3-10 (secret binding details);
- DC-3-12 (restart counts);
- the DC-3 nits on SQL CPU/disk limits and OAuth/terms.

Crash loops (DC-3-12): the owner asked whether JS crashes can be told apart from ordinary Android kills.

- JS failures mostly don't kill the process.
- Process deaths are classified by Android's exit reasons. Only `CRASH`, `CRASH_NATIVE` and `ANR` count toward PiDroid's crash-loop breaker.
- Durable's `restartLimit` is a high backstop.
