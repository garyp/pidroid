# Stage 5: Initial Zoom Out Review

**Target:** `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md` (full file, draft as of commit `ac10dc9`)

**GoldfishContext:** `docs/egm-review/context/*` (Pi Durable README, A2UI Express spec, A2UI inference formats, PiDroid code survey, PiDroid branch survey)

**Reviewers:**

| Reviewer | Persona | Standard | Status |
|---|---|---|---|
| `egm-zoom-out` | `agents/zoom_out.md` | `zoom-out-standard` | completed |
| `egm-inventive-catalyst` | `agents/inventive_catalyst.md` | Mode: REVIEW | completed |

Line numbers refer to the draft as reviewed.

---

## Part A: Zoom-Out reviewer

**Prerequisite (context sufficiency): passes.** The objective and motivation are clear, and the design addresses the root cause (agent out of the WebView, in a Rust-owned process) rather than patching symptoms.

The main risk is not the overall shape. Several v1 mechanisms either duplicate what Pi Durable already does, or were built for needs that v1 explicitly defers.

### 🟡 ZO-1: Per-model compaction is planned as a workaround, but Durable already has it (L372, L354)

- **Finding:** Durable documents `settings.compaction.modelOverrides`, keyed by `"provider/modelId"`, plus per-conversation `configure({ compaction })` (README Compaction section).
- **Fix:** Drop the router-side compaction workaround. Settle the "check whether Durable has virtual models" hedge from the README too.

### 🟡 ZO-2: Overlapping, self-contradicting approval mechanisms (§6.4 L269–279)

- **Finding:** Three paths are described:
  - a `beforeTool` signal-sleep;
  - `NeedsApproval` raised mid-`execute()`, then signal-sleep;
  - `beforeTool` confirmations minting single-use grants.

  The text also says arguments are "frozen" in one place and "no need to freeze" in another.
- **Hidden cost:** Durable's parked tools re-run `execute()` from the top when they wake (README lines 394–426). Any side effects before the failing host call therefore repeat.
- **Fix:** Pick one path. Suggested: `beforeTool` declares the capabilities the call needs, and the user's answer mints Rust grants. Keep `NeedsApproval` only as a fail-closed error that is never parked.

### 🟡 ZO-3: Privacy-label machinery is too heavy for "a guard against mistakes," and its data flow is unspecified (L304–316)

- **Too heavy:** Four levels, label accumulation and per-conversation egress tokens amount to an adversarial protocol for a non-adversarial goal.
- **Unspecified:** The doc never says how Rust learns which conversation a read belongs to. Host calls carry a principal, not a conversation.
- **Not stronger:** The token is requested by JS asserting its own conversation id, which is no stronger than passing the conversation id directly.
- **Fix:** Use a per-conversation "local only" flag checked at one choke point, with cloud model requests going through a host call such as `model.request(conversationId, …)`. Specify accumulation, or drop it in v1.

### 🟡 ZO-4: Model scheduling and routing are designed ahead of measurements (L356–361, L353, L366)

- **Finding:** These are all specified before the spikes that would justify them:
  - preemption at token boundaries, with resume from a LiteRT session clone;
  - thermal- and memory-aware routing;
  - two prefix-reuse mechanisms (session clone plus the old prefix-delta).
- **Fix:** A simple priority queue with no preemption. Add preemption and thermal routing only if Phase 2 data shows they are needed. Choose one prefix-reuse mechanism after the spike.

### 🟡 ZO-5: Two local engines in the v1 core, without a model that needs the second (L343–348, L522, L574)

- **Finding:** No GGUF-only model is in the initial picks. LiteRT-LM's C API is cross-platform, which undercuts llama.cpp's desktop and testing rationale. llama.cpp also adds special-case rules, a second build chain and about 12 MiB per ABI.
- **Fix:** Justify llama.cpp with a concrete v1 need, or defer it. Phase 2 would then ship LiteRT-LM only, with Linux tests on LiteRT-LM CPU or the mocked provider.

### 🟡 ZO-6: The on-device repo-change loop exceeds v1 needs (L486–492, L265, L552)

- **Finding:** Cloning the whole Flutter, Rust and Kotlin repo onto a phone that can't build or test it adds `gix` and a `repo:` capability class for output that can't be verified on the device.
- **Fix:** Delegating to a cloud coding agent and tracking the PR with a Durable task is the only v1 path.

### 🟡 ZO-7: Per-provider secret-placeholder rewriting is a fragile coupling, missing from Risks (L291–294, §12)

- **Finding:** Rust would depend on the internals of an experimental JS package's auth headers.
- **Fix:**
  - Limit v1 to the providers actually used.
  - Add this coupling to §12.
  - Check whether pi-ai accepts a custom fetch or header hook.

### 🟢 ZO-8: Photon replacement and the image-seam spike item are not needed for v1 (L79, L213, L533)

- **Finding:** Durable's `read` tool works without an image processor. It passes PNG, JPEG, GIF and WebP through and refuses anything else.
- **Fix:** Leave image processing out of v1.

### 🟢 ZO-9: Alarm coalescing is described as core work, but `onWake` already gives the earliest `at` and `active` (L184)

- **Fix:** Arm one alarm from `harness.wake()`, and adopt Durable's recovery heartbeat pattern.

### 🟢 ZO-10: "Templates/macros" and "catalog templates" are unspecified (L370, L417, L423, L564)

- **Fix:** Reference A2UI's own `_template(...)` and macros instead of implying a new template format.

### 🟢 ZO-11: Speculative tiers and runtimes are mixed into the v1 sections

- **Covers:** Tier 3, just-bash, Pyodide, the tsc/tsgo measurement, and `exec`.
- **Fix:** Move them to a single "Later" section.

### 🟢 ZO-12: Build-level details at architecture altitude, and duplicated in §13

- **Covers:** JNI rules, the stop-scanner and backend probe, packaging flags, the Kotlin `NoSuchMethodError`, and the `dataSync` time cap.
- **Fix:** Keep them once, in a porting checklist or appendix.

### 🟢 ZO-13: Capability-schema codegen is undefined (L121–126)

- **Fix:** Name JSON Schema plus existing generators, so nobody writes a custom codegen.

### 🟢 ZO-14: Signed, remotely updatable model catalog is unnecessary for a sideloaded app (L378)

- **Fix:** Ship the catalog in the APK and update it with releases.

### 🟢 ZO-15: The `JsHost` trait should collapse to the chosen engine after Phase 0 (L206)

### 🟢 ZO-16: Editorial

- Stray ";" at L384.
- "A2UI packages are pre-1.0" reads as contradicting "A2UI 1.0". Say "package versions are pre-1.0; the protocol is 1.0".

**Zoom-out verdict:** no Blockers. The direction is sound. Simplify by:

- deleting what Durable already provides (ZO-1, 8, 9);
- collapsing doubled mechanisms (ZO-2, 4, 5);
- shrinking v1 privacy, scheduling and repo-change machinery to what a single-user mistake guard needs (ZO-3, 4, 6).

---

## Part B: Inventive Catalyst (REVIEW mode)

**Verdict:** false compromises found. Real platform limits are treated as fixed: W^X, no AVF, AICore foreground-only, RAM, the Doze rate limit, and the polyglot cost.

### 🟡 IC-1: Model engines share the core's crash domain (L175, L189, L85–87, L345–346, L371, L565)

- **Finding:** Accepted as unavoidable:
  - llama.cpp's grammar is off because `abort()` kills the app;
  - a LiteRT misconfiguration aborts everything;
  - a memory-limiter kill during inference takes down the core, the JS host and the UI.
- **Resolution:** A dedicated `:inference` process, like `:downloader`. An engine death becomes an ordinary engine error, and grammar-on becomes viable. Add a circuit breaker that disables repeatedly dying engines or variants.
- **Liabilities:**
  - inter-process communication on the token stream (first-token latency);
  - session clones and the KV cache must be addressed across the process boundary;
  - reloads after each death;
  - a bound-service lifecycle;
  - no budget gain if the limiter counts per app rather than per process (spike 0.3 should check).

### 🟡 IC-2: The router relies on memory state the platform won't provide; retries repeat the same fatal config (L353, L87, L565, L187)

- **Resolution:**
  - Treat an interrupted local-inference attempt as the memory signal.
  - Record engine, variant and KV size in Rust.
  - On retry, step down: smaller KV, then E2B, then cloud if the label allows, otherwise wait.
  - Let the learned ceiling decay back up slowly.
- **Liabilities:** unrelated kills lower quality; harder to reproduce; extra persisted state.

### 🟡 IC-3: The wake design has no wakelock, no recovery heartbeat while active, and Doze-rate retries even while alive (L181–186, L166)

- **Finding:**
  - In onWake mode Durable arms no in-process timers.
  - A foreground service does not keep the CPU awake.
  - The doc drops Durable's roughly 60 s recovery heartbeat.
- **Resolution:** A two-path waker. While alive and `active`: a partial wakelock plus an in-process Rust timer. Always: one exact-alarm backstop, used as the heartbeat while active and as the earliest deadline while idle.
- **Liabilities:** battery cost (cap it and audit it); double `resume()` (guard the foreground-service start); a wakelock permission to justify.

### 🟡 IC-4: The extension-isolation model contradicts how Durable extensions work (L156–157, L245, L249, L566)

- **Finding:**
  - The Harness calls extension function objects directly, and copy-only values can't carry functions.
  - A shared QuickJS runtime means one extension's busy loop or heap growth hits the core.
- **Resolution:** One rquickjs `Runtime` per extension, with its own heap limit and interrupt handler. The SDK registers proxy stubs in the core registry, and every hook, section, wrap and tool goes through Rust-mediated, schema-validated calls. Built-ins use the same path.
- **Liabilities:**
  - serialization and an async hop per call;
  - **any Durable hook or section that must be synchronous is a problem** (check in the spike);
  - harder debugging;
  - more baseline memory;
  - the proxy layer is security-critical.

### 🟡 IC-5: The engine decision is framed as QuickJS-without-WASM vs V8 (L213, L218–222, L79–80, L251, L187)

- **Resolution:** Give QuickJS a minimal `WebAssembly` API backed by a pure-Rust WebAssembly interpreter such as wasmi, which needs no JIT. Upstream `InlineCodemodeSandbox` (`quickjs-wasi`) then runs unchanged with its own replay contract. Alternatively use Durable's `RemoteCodemodeSandbox` seam behind the broker.
- **Liabilities:** slow (acceptable for I/O-bound codemode); the WebAssembly API shim is new security surface; WebAssembly memory never shrinks, so instances need teardown.

### 🟢 IC-6: Store surfaces as template plus data model, not opaque snapshots (L401–404, L370)

- **Resolution:** Data-only refreshes through `updateDataModel`, with no model in the loop.
- **Liabilities:** template versioning; a two-part schema.

### 🟢 IC-7: Unify secret placeholders and egress tokens (L291–294, L309–315)

- **Finding:** `beforeProviderRequest` replaces the request *body* and may not be able to set headers.
- **Resolution:** Make the placeholder itself the short-lived, per-conversation and per-provider token, minted by Rust at API-key resolution.
- **Liabilities:** requires per-request key resolution (check in spike 0.1).

### 🟢 IC-8: Apply label checks to non-model egress cheaply (L316)

- **Resolution:** The SDK host-call shim passes the invoking task's `conversationId` with the principal, so Rust can apply the same label policy to `net:` and codemode `fetch`.
- **Liabilities:** only as strong as Tier 0; more refusals for extensions.

### 🟢 IC-9: PR tracking via push instead of polling (L492)

- **Resolution:** CI pushes through UnifiedPush or ntfy, or drop PR tracking and rely on Obtainium release polling.
- **Liabilities:** an external push dependency and its secret; background foreground-service start rules.
