# Stage 7: Critic Review, Round 3

**Target:** the design doc at commit `74e4ed9`.

| Reviewer | Status | Blocker | Major | Nit |
|---|---|---|---|---|
| `egm-design` (DC-3-n) | completed | 0 | 12 | 11 |
| `egm-structural` (ST-3-n) | completed | 0 | 6 | 8 |
| `egm-style` (SY-3-n) | completed | 0 | 12 | 29 |

**Clean round?** No: unsettled Majors remain.

## egm-design (DC-3-n)

### 🟡 Major

1. **Image beacons bypass egress.** Catalog components that load remote resources (Image, media, images inside Markdown) are fetched by Flutter directly, outside the Rust egress checks. An agent could use one to leak data in an image URL.
2. **Re-tests can't catch Durable changes.** Extension re-tests run against mocked Durable APIs, so they can't detect Durable API changes. The tests are agent-written, and running them at start-up takes N×10 s with no limit.
3. **Budgets can't be enforced by Rust.** The foreground/background tag and the token accounting both come from the untrusted runtime.
4. **Some scopes look enforced but aren't.** "Per conversation" grant scopes and the `db` "own namespace" both depend on identity reported by the runtime.
5. **Export omits `/extensions`.** After a restore, pins and conversations refer to code that no longer exists. It's also not stated which parts of `policy.db` get restored.
6. **The agent runtime has no watchdog.** It has no memory cap or CPU budget, so a hang is never reported.
7. **Codemode option A blocks the runtime.** `InlineCodemodeSandbox` runs on the calling thread, so a script blocks the agent runtime. That contradicts "separate sandbox runtime".
8. **`ask` approvals inside codemode break the script.** A nested tool call that parks for approval runs into codemode's `timeout_ms` and replay rules.
9. **Approvals only work for tool calls.** A capability discovered at runtime (pagination URLs, redirects) and work outside tool calls (background `fetch`) have no way to get an `ask` approval.
10. **Only the model provider can use secrets.** There is no injection path for other secrets, and `pidroid:secrets` is unspecified.
11. **The Rust core's lifecycle has no owner.** Nothing says who initializes it on an alarm or boot wake, or how Dart attaches to it.
12. **Routine Android kills count as crashes.** Durable's `restartLimit` (default 5) counts every process death. On Android that can fail legitimate work.

### 🟢 Nit

- No body binding for write approvals.
- Surface writes aren't validated, and a bad surface could break Home on every start.
- Extensions must share the same Durable module instance as the app, and must be re-registered before `resume()`.
- `synchronous=NORMAL` combined with power loss can repeat a side effect.
- The SQL lockdown has no CPU or disk limits.
- The process-split cost was measured on Linux only.
- Alternatives are missing for "rebuild vs evolve" and for SQLite vs JSONL.
- The spike 3.1 rule is ambiguous.
- The wording of approval step 6 is off, and "only Rust delivers the signal" can't be enforced.
- The repo handoff token and the injection path to the cloud agent are missing from §9.
- The OAuth refresh path in pi-ai and the provider's terms are unconfirmed.

## egm-structural (ST-3-n)

### 🟡 Major

1. Two "given up" items aren't in §9: install/pins are integrity controls only, and the conversation tag is advisory.
2. No end-to-end data flows (user turn, background wake).
3. The diagram puts the downloader inside the app process, and doesn't show the trusted approval channel.
4. §6.3 has no rows for the sandbox runtime, the TS toolchain/loader, or the approval channel. The approvals channel is ambiguous.
5. "v1" is undefined.
6. Alternatives:
   - codemode has no rejected options;
   - swc's rejection has no reason;
   - SQLite vs JSONL isn't evaluated.

### 🟢 Nit

- An unlinked §9 reference, and inconsistent "Later"/"later".
- The *(proposed)* markers are incomplete, and observability is missing from §13.
- Mixed sub-heading styles.
- The engine table has no caption.
- Inconsistent OD tags on §8 headings.
- Glossary gaps: OPFS, AVF, Doze, zRAM, GBNF, Obtainium, NPU.
- Targets have no matching tests.
- The title uses an em dash.

## egm-style (SY-3-n)

### 🟡 Major

1. "v1" is undefined.
2. There are two different per-turn overhead budgets (50 ms and 100 ms).
3. The codemode A→B criterion is inconsistent.
4. The bake-off rule is ambiguous and contradicts itself.
5. W^X is used in two senses.
6. "No API of our own" overclaims.
7. "No worse than a hijacked agent" overclaims.
8. "Remove the need" overclaims.
9. The QuickJS/V8 figures are unsourced.
10. "Concrete parameters" is both required and "where known".
11. Inline *(proposed)* markers are partial.
12. The "so … guarded" statement on duplicate service starts is a non sequitur.

### 🟢 Nit (29)

Calibrations, relocations and wording, including:

- 63–67% Express figures;
- the derivation of the 90 s target;
- what "every side effect" means;
- the `USE_EXACT_ALARM` policy;
- "integrity, not a security boundary";
- "confirmed" vs "to be confirmed";
- moving 429 handling under concurrency;
- vague thresholds;
- "safely";
- "contains";
- slower/faster stated as fact;
- "small", "large", "most mature", "lower momentum";
- "supply-chain safety";
- "documented target";
- the Scalability row;
- the "core boot" boundary;
- "fast follow".
