Status: resolved (interactive breakdown, 2026-11-24)

# Goldfish Annotated Review Report: Stage 7, Round 1

- **Target:** `docs/superpowers/specs/2026-11-24-pidroid-next-architecture-design.md` (full file)
- **Inputs:** the Stage 7 round 1 findings (`critic_report.md`). The resolver also folded in the Stage 5 findings (`zoom_out_report.md`) and the Stage 6 findings (`comprehension_report.md`). In EGM, Stage 7 is the only stage that applies fixes, so this is the place to handle all three.
- **Layout:** about 120 findings overlap heavily, so they are grouped into **resolution themes**. Every finding id appears in exactly one theme, listed in the traceability matrix at the end.
- **Categories:**
  - **PROPOSE FIX:** valid; edit the doc.
  - **CONTEST:** inaccurate; evidence cited.
  - **ESCALATE:** needs the project owner's knowledge.
  - **DECLINE:** a nit that is recorded but not fixed.

Because of the number and depth of the fixes, the doc will be **rewritten**, not patched. The section structure stays recognisable.

---

## ESCALATE (needs the project owner)

### E1. Owner decisions have no linked record

- **Severity:** 🔴 Blocker (part of ST-1-1) and 🟡 Major (DC-1-6, part).
- **Finding:** The doc says "the user chose A", "decided with the user" and so on. Those decisions were made in conversation with the project owner, and no reviewer could read that conversation.
- **Proposed handling:**
  - Add `docs/superpowers/decisions/2026-11-24-pidroid-next-owner-decisions.md`, recording each owner decision with its date and the stated reason.
  - Link it from the doc.
  - Give every decision a technical rationale in the doc, so that no rejection rests on "the owner chose".
- **Owner action:** confirm that the record is accurate once it is written.

### E2. llama.cpp moves out of the v1 core

- **Severity:** 🟡 Major (ZO-5).
- **Finding:** No v1 model needs llama.cpp. It brings a second build chain (CMake + NDK, about 12 MiB per ABI) and its own special-case rules.
- **Proposed fix:** Phase 2 ships LiteRT-LM only. Keep the `ModelEngine` trait and port the llama.cpp branch as an optional Phase 2b, triggered when a wanted model exists only as GGUF or when the LiteRT path misses on Linux.
- **Why escalated:** you asked about that branch specifically. Confirm that deferring it is acceptable.

---

## PROPOSE FIX

### T1. Extension isolation and the Durable bridge

- **Severity:** 🔴 Blocker (DC-1-1), plus IC-4, DC-1-13, DC-1-20 and DC-1-18.
- **Problem:** Durable calls extension functions in-process and passes live `api`/`tx` objects. Copy-only cross-context values can't support that. Extensions holding `api`/`tx` could commit any harness state as the core principal.
- **Fix:** an explicit **SDK bridge**.
  - Each Tier-1 extension runs in its **own `rquickjs` Runtime**, with its own heap limit, interrupt handler and quotas (heap, DB/file size, wake frequency).
  - In the core runtime, `@pidroid/sdk` registers **proxy** tools, hooks and sections with Durable.
  - Calls cross the bridge as async, schema-validated messages through Rust.
  - Extensions **never get Durable's `api`/`tx`**. They get a narrow SDK: their own tool results, their own documents (namespaced), `ctx.*` capabilities, and scheduled tasks via the SDK.
  - Built-ins use the same bridge.
- **Nested calls:** a tool's nested `executeTool` runs under the **callee's** principal only if the callee declares the caller in `callers`. Extension tools default to `callers: ["model"]`.
- **Hot reload:** the old runtime stays alive until its running calls drain.
- **Spike 0.1 criterion:** one tool, one hook and one section across runtimes. The spike must also find out whether any Durable hook or section has to be synchronous. If one does, that surface is core-only.

### T2. One approval mechanism

- **Severity:** 🟡 Major. Covers ZO-2, CO-2, CO-3, SY-1-4, DC-1-10 and DC-1-17.
- **Fix:**
  - **Declare up front.** Each tool declares the capabilities it needs (static, or computed from its arguments). The core's `beforeTool` hook asks Rust to check them **before `execute()` runs**.
  - **Approve while parked.** If a grant is missing but allowed by the manifest as "ask", the call parks on a signal. **Only Rust** delivers that signal, from the dedicated approval channel. The answer mints a Rust grant bound to the exact arguments.
  - **Re-check on wake.** The grant is checked again when the call wakes, so nothing re-runs after a side effect.
  - **Fail closed inside `execute()`.** A missing capability there is a plain error, never a park.
  - **Manifest is the ceiling.** Extensions can never receive capabilities outside their approved manifest.
  - **Core-only capabilities:** `install:extension`, pin minting, and repo/CI handoff.
  - **§13 wording:** "frozen approved args" becomes "approval bound to exact arguments, enforced in Rust".

### T3. Privacy labels simplified to the owner-approved v1 guard

- **Severity:** 🟡 Major. Covers ZO-3, IC-7, IC-8, DC-1-2, DC-1-3, CO-15, SY-1-2 and ZO-7.
- **Remove the egress-token protocol and the four-level accumulation.**
- **The v1 flag.** Each conversation has a **`localOnly` flag**. It is set:
  - by the user;
  - by default for new conversations, if the user chooses that;
  - automatically, when a tool from an extension or mount marked `private` runs in that conversation.
- **Inheritance:** children and forks inherit the flag, and compaction uses the same path.
- **One choke point.** All model requests, including compaction and SDK `ctx.model`, go through a **core-owned model gateway**. That is a pi-ai provider wrapper in the core runtime, not an extension.
  - The gateway tags each request with its conversation id.
  - Rust refuses cloud hosts for `localOnly` conversations.
  - How the id travels (pi-ai per-request `fetch`/headers, or Rust-side adapters for the one or two providers used) is checked in spike 0.1.
- **Attribution through the bridge.** Extension host calls carry the invoking conversation id, supplied by the bridge, not the extension. Calls with no conversation use the extension's own `private` marking.
- **Non-model egress** (`net:`, codemode `fetch`) stays out of the label scope, as the owner decided. It is listed in the risk register. Revisit before the first public release.

### T4. Secrets are bound to origins

- **Severity:** 🟡 Major. Covers DC-1-8 and ZO-7.
- **Fix:**
  - Each secret is stored with an **origin allowlist**.
  - Rust substitutes the placeholder only on requests to those origins, made by a principal holding the inject grant.
  - A placeholder seen anywhere else is refused and audited.
  - v1 supports only the providers actually used.
  - The pi-ai coupling goes into the risk register, mitigated by recorded-request tests.

### T5. Reuse what Durable already provides

- **Severity:** 🟡 / 🟢. Covers ZO-1, ZO-8, ZO-9 and ZO-10.
- **Fix:**
  - Per-model compaction uses Durable's `compaction.modelOverrides`.
  - Leave out the image processor in v1. Durable's `read` passes common formats through without one.
  - Arm alarms from `harness.wake()`.
  - Use A2UI's own `_template` and macros, not a new template system.

### T6. Lifecycle: heartbeat, wakelock and in-process timers

- **Severity:** 🟡 Major. Covers IC-3 and DC-1-4.
- **Fix — two-path waker:**
  - **While the process is alive and Durable reports `active`:** hold a capped partial wakelock and run an in-process Rust timer for short sleeps.
  - **Always:** keep one exact-alarm backstop armed. It is Durable's ~60 s recovery heartbeat while active, and the earliest deadline while idle.
  - Guard against double-starting the foreground service.
  - Emulator test: crash mid-turn with the app closed, then confirm recovery.

### T7. Inference crashes and memory

- **Severity:** 🟡 Major. Covers IC-1, IC-2, DC-1-14 and ZO-4.
- **v1 keeps inference in-process.** This is an accepted risk, recorded in the register, because a separate `:inference` process adds Binder streaming and cross-process session management.
- **Mitigations:**
  - Durable resumes after a crash.
  - Interrupted local-inference attempts are recorded in Rust. Retries step down: smaller KV cache, then a smaller model, then cloud if the flag allows, otherwise wait.
- **Spike 0.3** checks whether Android's memory limiter counts per app or per process. A separate inference process is revisited if it counts per process, or if crash rates warrant it.
- **Scheduling:** a simple priority queue (foreground first) with **no preemption**, and no thermal or memory routing.
- **Prefix reuse:** one mechanism, chosen after spike 0.2.
- **Clone latency:** marked "expected; measured in 0.2".

### T8. Sandboxed code runs in WebAssembly

- **Severity:** 🟡 Major. Covers DC-1-7 and IC-5.
- **Fix:**
  - Give the QuickJS host a `WebAssembly` API backed by a pure-Rust Wasm interpreter (wasmi, or Wasmtime's Pulley interpreter; no JIT, so no W^X issue).
  - Tier 2 (codemode, scratch code, tests of unapproved extensions) runs `pi-codemode`'s upstream `InlineCodemodeSandbox` (`quickjs-wasi`) **unchanged**.
  - Agent-written code is then memory-isolated by Wasm, not just by a C interpreter. Durable's replay contract comes from upstream instead of being re-implemented.
  - This removes the codemode trigger for choosing V8.
- **Accepted risk, recorded:** Tier-1 extensions run in native QuickJS in-process. They are user-approved code.
- **Secrets** are decrypted only transiently in Rust at egress.

### T9. Repo changes go through a cloud coding agent

- **Severity:** 🟡 Major. Covers ZO-6, DC-1-9 and IC-9.
- **Drop** on-device git (`gix`) and the `repo:` capability for v1.
- **The agent hands the change off** to a cloud coding agent (an issue or task carrying a spec), and the owner reviews and merges.
- **CI rules:**
  - Signing runs only on tag or protected-branch workflows.
  - PR builds have no secrets.
  - Tokens are fine-grained, with no `workflow` scope.
  - Workflow and config changes are flagged.
- **Tracking:** Obtainium release polling is the update signal, with no PR polling. Push notifications come later if needed.

### T10. Surfaces: template plus data, readable by Rust

- **Severity:** 🟡 / 🟢. Covers IC-6 and DC-1-15.
- **Fix:**
  - Surfaces are stored as (components + data model) in a **Rust-owned table**, so Home renders before the JS host boots.
  - Extensions refresh data via A2UI data-model updates, without involving a model.
  - Structural regeneration goes through the inference queue.

### T11. Renderer functions with external effects

- **Severity:** 🟡 Major. Covers DC-1-5 and SY-1-3.
- **Fix:**
  - Agent-usable catalogs exclude renderer functions that have external effects.
  - `openUrl` and share go through core capabilities (`device:intents.open`, `device:share`).
  - The §7 table lists all four UI→core message kinds.

### T12. Data durability and upgrades

- **Severity:** 🟡 Major. Covers DC-1-12 and SY-1-1.
- **Fix:**
  - Take a pre-migration snapshot of all DBs on every app or Durable upgrade.
  - Provide manual export and backup (a zip of the DBs plus files).
  - Add a test that opens the previous release's DB with the new build.
  - On `storage_failed`: show an Inbox error and reopen. Durable reopens consistently.
  - Calibrate the durability goal to "survives process death; the newest commit may be lost on power loss (WAL NORMAL)".

### T13. Spikes, thresholds and fallbacks

- **Severity:** 🟡 Major. Covers DC-1-11, CO-4, CO-7, CO-9, ST-1-4 and SY-1-5.
- **Fix:**
  - Number the spikes 0.1–0.4 explicitly.
  - Give each spike go/no-go thresholds, with the design change each failure triggers.
  - Spike 0.4 = Express vs direct JSON **on device** (Gemma 4 E2B). The cloud format is the SDK default.
  - Define the replay contract briefly (virtual clock, seeded randomness, journaled tool results), with a link.
  - Calibrate the Express numbers (thinking-off, measured on gemini-3.8-flash) and drop the unsourced 3× claim.
  - **Fallback if on-device quality fails:** the `localOnly` default stays off. Users opt in per conversation, and cloud stays available for unmarked conversations.

### T14. Alternatives section and risk register

- **Severity:** 🔴 / 🟡. Covers ST-1-1 (rest), ST-1-2, ST-1-3, DC-1-6 (rest) and ZO-7.
- **Consolidated Alternatives section** with short trade-offs and rejection reasons for:
  - the harness (Pi Durable vs pi-coding-agent vs a custom loop on pi-agent-core);
  - the agent→UI protocol (A2UI vs MCP Apps vs a custom JSON UI);
  - JS host placement (in-process vs Jetpack JavaScriptSandbox vs hidden WebView);
  - process topology;
  - the JS engine;
  - transpiler;
  - foreground-service type;
  - Flutter renderer;
  - secrets approach;
  - label enforcement;
  - surfaces storage;
  - and the UI shell (with concrete B and C trade-offs).
- **One risk register**, including:
  - security limits (in-process Tier 1, label scope, pi-ai coupling);
  - build risks (V8, `llrt_modules`);
  - Express latency;
  - Play policy (`specialUse`, exact alarms);
  - scalability limits (single device, single SQLite writer, memory).

### T15. Comprehension: glossary and links

- **Severity:** 🟡 Major. Covers CO-1, CO-8, CO-12, CO-13, ST-1-16 and SY-1-21.
- **Fix:**
  - Add a glossary of the Durable and A2UI terms the doc relies on, plus local terms (UIDT, principal, builder, and so on).
  - Link the sources: in-repo copies under `egm-review/context/`, plus upstream URLs.

### T16. Phasing: a minimal SDK in Phase 1

- **Severity:** 🟡 Major. Covers CO-5.
- **Fix:** Phase 1 builds the SDK bridge, capabilities and built-ins. Phase 3 adds on-device transpile, authoring, the Tier-2 sandbox and skills.

### T17. Scope and wording

- **Severity:** 🟡 Major. Covers CO-6, SY-1-6, SY-1-7, SY-1-8, SY-1-9, DC-1-21, ST-1-15 and CO-11.
- **Fix:**
  - Header: "The branch starts empty; selected code is copied in during implementation."
  - Use "project owner" vs "user".
  - Replace "my call" with "(proposed)", indexed in §14.
  - Define "core" as the Phase 1–4 deliverables.
  - Make the goals measurable: time to Home, background stall after a kill, and so on.
  - Calibrate subjective table cells to checkable properties.

### T18. Structure and editorial

- **Severity:** 🟢. Covers ST-1-5 to ST-1-14, CO-10, CO-14, CO-16, ZO-11 to ZO-16, and SY-1-10 to SY-1-26 (except SY-1-21, which is in T15).
- **Fix:**
  - Fix the cross-references (§9.4, §12, §7→§6.4).
  - Give the problem statement its own heading.
  - Fix the diagram alignment and the `text` fence.
  - Fix list spacing and stray semicolons.
  - Clarify the table cells.
  - Remove the duplicated old-install line.
  - Move speculative items (Tier 3, bash, Python, type-check) into a "Later" section.
  - Move build-level lessons into a porting appendix.
  - Name JSON Schema plus existing generators for the codegen.
  - Ship the model catalog in the APK.
  - The `JsHost` trait collapses after Phase 0.
  - Use "protocol 1.0, packages 0.x".
  - Calibrate the wording ("six releases checked", "expected <10 ms", "Phase 2 test:", "before the first public release", and so on).
  - Remove contractions.
  - Note that Qwen3.5 2B/4B is a deliberate change from the branch's 0.8B/9B.
  - Add the LiteRT 0.14 version to the Kotlin note.
  - Define "power users".

### T19. Security hygiene

- **Severity:** 🟢. Covers DC-1-16 and DC-1-19.
- **Fix:**
  - The SSRF check runs on resolved addresses at connect time, for every redirect hop.
  - Add an adversarial test suite (malicious extension, bridge-escape attempts, placeholder exfiltration, prompt-injection eval for `localOnly`) to the Phase 1–3 exit criteria.

---

## CONTEST

None. Every finding was either valid or needs the owner's knowledge.

## DECLINE

None. All nits are fixed cheaply in T18.

---

## Traceability Matrix

| Theme | Findings |
|---|---|
| E1 | ST-1-1 (attribution), DC-1-6 (attribution) |
| E2 | ZO-5 |
| T1 | DC-1-1, IC-4, DC-1-13, DC-1-18, DC-1-20 |
| T2 | ZO-2, CO-2, CO-3, SY-1-4, DC-1-10, DC-1-17 |
| T3 | ZO-3, IC-7, IC-8, DC-1-2, DC-1-3, CO-15, SY-1-2 |
| T4 | DC-1-8, ZO-7 |
| T5 | ZO-1, ZO-8, ZO-9, ZO-10 |
| T6 | IC-3, DC-1-4 |
| T7 | IC-1, IC-2, DC-1-14, ZO-4 |
| T8 | DC-1-7, IC-5 |
| T9 | ZO-6, DC-1-9, IC-9 |
| T10 | IC-6, DC-1-15 |
| T11 | DC-1-5, SY-1-3 |
| T12 | DC-1-12, SY-1-1 |
| T13 | DC-1-11, CO-4, CO-7, CO-9, ST-1-4, SY-1-5 |
| T14 | ST-1-1 (alternatives), ST-1-2, ST-1-3, DC-1-6 (alternatives) |
| T15 | CO-1, CO-8, CO-12, CO-13, ST-1-16, SY-1-21 |
| T16 | CO-5 |
| T17 | CO-6, CO-11, SY-1-6, SY-1-7, SY-1-8, SY-1-9, DC-1-21, ST-1-15 |
| T18 | ST-1-5 to ST-1-14, CO-10, CO-14, CO-16, ZO-11 to ZO-16, SY-1-10 to SY-1-26 (except SY-1-21) |
| T19 | DC-1-16, DC-1-19 |

---

## Resolution decisions (interactive breakdown with the project owner)

| Item | Decision |
|---|---|
| E1 | Add the fact: owner-decision record written (`docs/superpowers/decisions/2026-11-24-pidroid-next-owner-decisions.md`). |
| E2 | **Changed.** Subagent research found the original llama.cpp rationale (reliable tool calling; GGUF availability; Ente Ensu as the reference). Resolved as an engine bake-off: ship whatever passes. The owner also moved on-device models to a fast-follow phase after a cloud-only v1. |
| T1 | **Replaced** by the owner's boundary model: Rust is the only hard boundary, and all JS (Pi Durable plus extensions) is untrusted. The message-only runtime interface comes now; the `isolatedProcess` split comes before public release. The per-extension SDK bridge is dropped. An advisory per-extension layer is "Later" and is kept possible by the SDK wrapper. |
| T2 | Accepted, reshaped by T1: Rust grants (allow / ask / deny), up-front declaration, a park before `execute()`, signals only from Rust, and core-only capabilities. |
| T3 | **Skipped.** Privacy labels are deferred until after on-device models, with their own design. The model gateway is kept. |
| T4 | Accepted. |
| T5 | Accepted. |
| T6 | Accepted. |
| T7 | Accepted, moved to the on-device phase. v1 uses a simple foreground-first queue. |
| T8 | Accepted, as defense in depth. |
| T9 | Accepted. |
| T10 | Accepted. |
| T11 | Accepted. |
| T12 | **Revised.** No pre-upgrade snapshots. Manual export is in v1; schema-versioned backup is "Later". |
| T13 | Accepted after research on QuickJS vs V8, prebuilt V8 and Jetpack JavaScriptEngine. QuickJS first, V8 via our own CI build as the fallback, and an `Intl` check added. Spikes 0.2–0.4 move to the on-device phase. |
| T14 | Accepted after surveys of agent harnesses and agent-UI protocols. Pi Durable and A2UI were confirmed. |
| T15 | Accepted. |
| T16 | Accepted with reordering: on-device models (Phase 3) come before release readiness (Phase 4). |
| T17 | Accepted. Targets are guidelines, not requirements. |
| T18 | Accepted. Correction: the JS-engine trait is **kept**, not collapsed, per the new goal of strict layer separation (OD-19). |
| T19 | Accepted. |
| New | Goal added: strict layer separation with clean, swappable interfaces (OD-19, §6.3). |

The document was rewritten to apply all of the above.
