Status: resolved (2026-11-24)

# Goldfish Annotated Review Report: Stage 7, Round 2

**Target:** `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md` (full file, commit `8578e16`).
**Inputs:** `critic_report_round2.md`.
**Settled from round 1:** privacy labels deferred (OD-15), no per-extension enforcement (OD-13), cloud-only v1 (OD-11). No finding reopens these.

**Main pattern.** After the boundary moved to "Rust only" (OD-13), several guarantees were still written as if Rust enforced them: exact-argument approvals, core-only install, pins, and conversation tags. Rust can't observe any of these. Each one either gets a Rust-side mechanism or moves to the "what is given up" list.

**Verification done while resolving.** DC-2-7's "no source" point holds against the context the reviewers had. However, the published `@earendil-works/pi-codemode` 1.6.0 package *does* export `InlineCodemodeSandbox` from `/portable` ("no Node imports", runs "anywhere else with WebAssembly", and takes your own compiled QuickJS `wasm` module). Its README is now in `docs/egm-review/context/pi-codemode-README.md`. The rest of DC-2-7 (cost, alternatives, separate fallback) still stands.

---

## ESCALATE

### E3. Should the extension SDK hide Pi Durable? (DC-2-6) 🟡

Agent-written extensions live on the device and are never rebuilt by CI. If `@pidroid/sdk` passes Durable's types and semantics straight through, every Durable upgrade can break installed extensions. In that case the "another harness is swappable" claim (OD-19) holds only for the core, not for extensions.

**Option 1: thin pass-through.**

- The SDK re-exports Durable's extension API, plus PiDroid helpers.
- Cheap.
- On app start, the core compares the stored app/SDK version with the running one. If they differ, it re-runs every installed extension's tests and disables any that fail, with an Inbox notice.
- Drop the swappability claim for extensions.

**Option 2: stable SDK.**

- `@pidroid/sdk` is PiDroid's own versioned API: tools, hooks, sections, tasks, `ctx.*`.
- It's implemented on Durable but exposes no Durable types.
- Semver plus the same re-test on version change.
- Keeps OD-19's swappability, at the cost of designing and maintaining an extension API.

**Proposal:** Option 1 for v1, with a note that Option 2 is the path if harness churn or swappability starts to matter. This fits OD-8 (don't over-engineer). Option 2 better fits OD-19.

---

## PROPOSE FIX

### U1. Lock down SQL access for the untrusted runtime (DC-2-1) 🔴

- Each facade connection opens exactly one database file.
- A SQLite authorizer (`sqlite3_set_authorizer`) denies:
  - `ATTACH` and `DETACH`;
  - `VACUUM INTO`;
  - `load_extension` (also disabled at build time);
  - every pragma except a short allowlist (e.g. `user_version`, `table_info`).
- Statement length and blob sizes are capped.
- `policy.db` and `surfaces.db` are never opened through the facade. The runtime reaches them only through typed capabilities.
- Added to the adversarial suite.

### U2. Make Rust's guarantees match what Rust can see (DC-2-2, DC-2-3, DC-2-12, DC-2-16, SY-2-5, SY-2-6)

**Approvals:**

- An `ask` approval binds **concrete host-call parameters**, which the approval request carries:
  - `net`: method plus URL (origin plus path);
  - `fs`: path plus operation;
  - `device`: the provider op plus its arguments.
- The card shows exactly those parameters.
- The resulting grant is single-use (or scoped as the user chooses), and Rust matches the next host calls against it.
- The "exact tool arguments" claim is removed. Appendix A changes to "approval bound to concrete host-call parameters".

**Install control and pins** move to "what is given up / integrity controls". They stop accidents and bugs from loading unreviewed code through the official loader, but a compromised runtime can `eval` and register code directly.

**The conversation tag is advisory metadata.** It is recorded as a constraint for OD-15: a future enforcing design must have Rust derive conversation identity itself (e.g. from the host-call task context that Rust assigns), or accept that labels are advisory.

**Approval UI wording:** "answered only through a trusted channel the runtime cannot reach; cards rendered by fixed UI from Rust data, with reserved trusted styling (e.g. a system-colored frame and lock badge) that no catalog component can produce."

**Goal 3 wording:** "Agent-written scripts (codemode, scratch code, tests) run in a separate sandbox runtime. Agent-written extensions run in the untrusted agent runtime, contained by Rust capability checks."

### U3. Secret placeholders only in adapter header fields (DC-2-4)

- Placeholders are substituted **only in the header fields defined by that provider's adapter**, toward the secret's origins.
- A placeholder found anywhere else is refused and audited, even when the request is to the right origin. "Anywhere else" means the body, the URL, or any other header.
- Added to the adversarial suite.

### U4. Specify export and restore (DC-2-5)

- **Snapshot:** a consistent copy of each live database via the SQLite backup API.
- **Encryption:** the export is encrypted with a passphrase the user chooses (e.g. `age`).
- **Secrets:** excluded from the export. They're wrapped with a Keystore key that never leaves the device, so the user re-enters them after a restore.
- **Restore:** a manual import that replaces all data after confirmation. Done with the agent runtime stopped.
- The §9 rows say "recoverable via export/restore".

### U5. Codemode sandbox: spike decides, with an alternative recorded (DC-2-7, DC-2-13, ST-2-2, SY-2-23)

Add a §8 row comparing the two options:

| | **A. WebAssembly API on QuickJS (wasmi/Pulley) + upstream `InlineCodemodeSandbox` unchanged** | **B. Native second rquickjs runtime + a PiDroid `CodemodeSandbox` port** |
|---|---|---|
| Replay semantics | Upstream fidelity | Must be ported or reproduced |
| Main cost | Implementing the JS `WebAssembly` API | Porting replay |
| Speed | Slower (two interpreter layers) | Faster |
| Isolation | Extra memory isolation | Separate heap only |

- Under OD-13 the extra memory isolation matters less, since the runtime is untrusted anyway.
- **Spike 0.1 builds A first.** If the WebAssembly API turns out too costly or slow, use B. Neither outcome triggers a switch to V8.
- **Extension tests run in a native separate rquickjs runtime** with mocked `ctx` (no WebAssembly layer). Phase 2 entry criterion: a reference extension's test suite runs there within 10 s.
- **Codemode timing** is added to spike 0.1's measurements.

### U6. Lifecycle accuracy (DC-2-8, DC-2-9, DC-2-15, DC-2-20, SY-2-3, SY-2-4)

- **Crash recovery wording:** "tool intents are committed before `execute()`; after a crash, tools declared `replay: "safe"` rerun, others return an `interrupted` result to the model. Built-in tools declare their replay policy."
- **Heartbeat:** a host-chosen ~60 s recovery heartbeat (the pattern in Durable's `onWake` example).
- **Foreground-service grace window:** the service stays up while work is active **or** the earliest `at` is within 2 minutes. This avoids start/stop churn.
- **Wakelock cap:** 10 minutes per acquisition, renewed while work is active, and audited.
- **Doze:** recovery after a kill relies on `setExactAndAllowWhileIdle`, which Doze can defer by minutes. The target changes to "~90 s outside Doze; within the platform's allow-while-idle window in Doze". Using `setAlarmClock` instead would put an alarm icon in the status bar, so it's rejected. A Doze-forced device test is added (`dumpsys deviceidle force-idle`).
- **`storage_failed`:** reopen with backoff (3 attempts). After that, stop in a terminal error state with an Inbox notice and offer export.

### U7. Cost budgets at the model gateway (DC-2-10, DC-2-17)

- A daily token/spend budget, plus a separate background budget. Both are user-set, with defaults.
- The gateway pauses background work once the background budget is spent.
- An Inbox alert at 80%.
- Provider 429 and quota errors use backoff with a Durable sleep.
- Cloud requests run concurrently (per-provider limit, default 4). Only local engines are one at a time.
- New §9 row: cost runaway.

### U8. Measure the process split early (DC-2-11)

- **Phase 1 measurement:** run the message protocol with the runtime in a separate Linux process.
- **Budget:** under 100 ms overhead per turn after the split (a guideline).
- **If over budget:** batch storage calls (one message per Durable commit transaction) before Phase 4.

### U9. Terms, conventions and owner-decision references (ST-2-3 to ST-2-6, SY-2-7, SY-2-8, DC-2-22)

**"Core" renames:**

| Today | Becomes |
|---|---|
| "core" (the trusted Rust component) | **Rust core** |
| Phases 0–2 | **foundation phases** |
| Phase 1 | "Phase 1: foundation" |
| "bundled core" | "bundled JS" |
| `core/harness` | `harness-adapter` |
| "core `beforeTool` hook" / "core-owned provider wrapper" | "runtime-side" (states plainly that they're untrusted) |

**Convention:** the opening sentence becomes "Proposals are indexed in §13". The inline *(proposed)* markers stay where they already are.

**Glossary additions:** pi-ai, VFS, SAF, SSRF, extension pin, trusted computing base, StrongBox.

**Owner-decision references:**

- Add OD-10 to the non-goals: no data migration from the current app, no side-by-side install, same package id.
- Add a line noting that OD-16 supersedes OD-11's "last phase" wording.

### U10. Alternatives completeness (ST-2-1, ST-2-2)

- **MLC rejected:** GPU-only via OpenCL/Vulkan, with no Tensor NPU path. Its momentum is lower and it has no proven tool-calling path on our models.
- **swc vs oxc:** both are viable. oxc is chosen for a smaller dependency tree and a single-purpose transformer API; there's no benchmark.
- **Tauri (B):** reasons listed separately:
  - a WebView UI;
  - its main benefit is gone;
  - mixed A2UI renderer maturity on mobile WebViews.
- **New row: repository changes.** On-device git vs handoff to a cloud agent vs manual only. Handoff wins: the device can't build or test the change, and the CI rules give supply-chain safety.
- **New row: codemode sandbox** (from U5).

### U11. Failure modes and spike bars (ST-2-7, ST-2-8, DC-2-18, DC-2-19, SY-2-9)

**Spike 0.1 splits into two kinds of check:**

- **Functional gates, each with its own fallback:**

  | Gate | Fallback |
  |---|---|
  | Conformance suites | Fix the adapters |
  | Kill/resume | Fix the adapters |
  | Gateway tagging | Use Rust provider adapters |
  | Codemode | Option B from U5 |
  | `Intl` | Polyfill, or V8 |

- **Performance guidelines (OD-18):** boot under 300 ms, under 50 ms per turn. The owner decides on narrow misses.

**If V8 also fails:** stop and revisit where the agent runs, as recorded in §8.

**On-device spikes:**

- Renumbered **3.1–3.3** and linked from §5 and §7.
- The bake-off set is enlarged to 100 cases, with a stated tolerance of about ±6 points. A difference under that counts as a tie, and a tie means both engines ship.

**§9:**

- Add rows for `storage_failed`, `task_faulted` and `task_outdated`, and for the Durable migration running without a backup (an accepted gap per OD-17).
- Measurement-only mitigations get concrete actions.

### U12. Calibrations and nits (SY-2-1, SY-2-2, SY-2-10, SY-2-11, SY-2-12 to SY-2-25, ST-2-9 to ST-2-12, DC-2-21)

**Evidence claims:**

- "Can run without Node" becomes "has no Node imports outside `*/node` subpaths; running without Node is unverified (spike 0.1)".
- The llama.cpp claim is split by source:
  - the PiDroid branch passed its emulator suite, with grammar off;
  - Ensu ships llama.cpp CPU with GBNF grammars;
  - neither has measured tool-call accuracy.
- The problem statement is made concrete. The current app has about 1.5k lines of Node stubs and listed workaround subsystems; the subjective wording goes.

**Defaults:** default grant modes per capability class:

| Capability | Default |
|---|---|
| `fs:/workspace` | allow |
| `fs:/files` | read allow, write ask |
| `net` | ask (first use per origin) |
| `device:share` and `device:intents.open` | ask |
| `secret:inject` | allow, for that secret's own origins only |
| `surface:write` | allow |
| `db:` | allow, own namespace |

**Express benchmark:** attributed to the A2UI project's eval (`core_v1_0`, gemini-3.8-flash). 67% fewer UI output tokens, and 23% fewer total tokens including thinking.

**Remove:**

- the unsourced "Express slower" write-up;
- the speculative "<10 ms" clone figure;
- the review metadata in the date line.

**Wording fixes:**

- Image pass-through limits: 2000×2000 px, 4.5 MB.
- Name the v1 provider. Proposal: Anthropic, with the choice confirmed in Phase 1.
- The repository handoff says "the cloud coding agent picks up".
- "Vendoring" gets a trigger: vendor if an upgrade breaks conformance.
- The notification listener is marked "Later".
- "Small parts earlier" becomes "SQL authorizer and placeholder tests in Phase 1".
- "Revisit remaining risks" points to the §9 rows marked accepted.

**Formatting:**

- H4 subheadings in §7.3.
- Consistently linked § references.
- Markdown links in Appendix B.

**Android documentation links:**

- AICore foreground-only rule;
- the Android 17 memory limiter;
- `dataSync` time limits;
- background starts of the foreground service from exact alarms.

---

## Traceability Matrix

| Theme | Findings |
|---|---|
| E3 | DC-2-6 |
| U1 | DC-2-1 |
| U2 | DC-2-2, DC-2-3, DC-2-12, DC-2-16, SY-2-5, SY-2-6 |
| U3 | DC-2-4 |
| U4 | DC-2-5 |
| U5 | DC-2-7, DC-2-13, ST-2-2 (codemode), SY-2-23 |
| U6 | DC-2-8, DC-2-9, DC-2-15, DC-2-20, SY-2-3, SY-2-4 |
| U7 | DC-2-10, DC-2-17 |
| U8 | DC-2-11 |
| U9 | ST-2-3, ST-2-4, ST-2-5, ST-2-6, SY-2-7, SY-2-8, DC-2-22 |
| U10 | ST-2-1, ST-2-2 (repo handoff) |
| U11 | ST-2-7, ST-2-8, DC-2-18, DC-2-19, SY-2-9 |
| U12 | SY-2-1, SY-2-2, SY-2-10, SY-2-11, SY-2-12 to SY-2-25 (except SY-2-23, in U5), ST-2-9 to ST-2-12, DC-2-21 |

**CONTEST:** none.
**DECLINE:** none.

---

## Resolution decisions

- **E3:** the owner asked whether a PiDroid SDK is needed at all. Resolved as **OD-21**: extensions are standard Pi Durable extensions, with per-extension `pidroid:*` host modules and a manifest, and no wrapper SDK. When the app version changes, installed extensions are re-tested.
- **U1–U12:** auto-accepted by the owner. All applied in the rewritten document.
