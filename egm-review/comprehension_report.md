# Stage 6: Comprehension Test

- **Target:** `docs/superpowers/specs/2026-11-24-pidroid-next-architecture-design.md`
- **FeatureRange:** full file. **DetailedRange:** N/A.
- **Reviewer:** `egm-comprehension` (`agents/comprehension.md`).
- **No document standard and no GoldfishContext:** the review tests whether the doc stands on its own.
- **Status:** completed.

**What this proposes**

The document proposes PiDroid Next, a rebuild of the PiDroid phone assistant on an orphan branch.

- **Rust core.** It is the only security boundary. It owns storage (SQLite), a virtual file system, network egress, secrets, model engines and a capability broker.
- **JS engine inside the core.** The core embeds one JS engine, likely QuickJS-ng (a spike decides). It runs the Pi Durable agent harness, pi-ai, the A2UI agent SDK and TypeScript extensions.
- **Extensions and permissions.** Each extension runs in its own context. Every side effect is a capability that Rust checks per caller ("principal").
- **Flutter UI.** It renders agent-generated A2UI "surfaces" on a Home board, plus an Inbox, Conversations, a Composer and Settings. It is a pure viewer with no agent state.
- **Kotlin.** Limited to thin Android adapters: the foreground service, alarms, the downloader, the keystore and device providers.
- **Self-extension, two ways.** The agent writes on-device TypeScript extensions, which are sandbox-tested, user-approved and hot-loaded. For low-level work it opens repository PRs, which the user merges and Obtainium installs.
- **Models.** Local models are the default for sensitive data: LiteRT-LM on the Tensor NPU first, llama.cpp second. Cloud models are reached only through Rust egress, gated by per-conversation sensitivity labels and short-lived egress tokens.
- **Phasing.** Work starts with four Phase 0 spikes, then four build phases.

**How the existing system works, per this document**

The current PiDroid is a Tauri app. It runs a Node-oriented Pi Coding Agent inside a WebView worker, and copies Pi Coding Agent's terminal UI: a monospace transcript, slash commands, settings-only model switching and telemetry footers.

Much of its code exists to work around that setup:

- Node stubs;
- OPFS sync-handle priming;
- worker-to-main IPC proxies;
- a hidden overlay WebView in a foreground service, which needs the "display over other apps" permission;
- base64 binary IPC;
- pull-based streaming to avoid Tauri Channel misrouting.

Other weaknesses:

- Secrets are kept in Stronghold, which has slow Argon2 saves.
- Permissions are enforced by a JS-side gate that has check-then-use gaps.
- There is no SSRF filtering.

It has some parts worth keeping:

- a UIDT downloader that runs in its own process;
- Rust modules for FS canonicalization, mounts, redirect-safe fetch, extension hash pins and JNI;
- OAuth logic;
- on side branches, a llama.cpp engine and a verified LiteRT-LM NPU path through a Kotlin host.

---

## Findings

### 🟡 CO-1: Pi Durable vocabulary is used without definition

**Lines:** 76–78, 167, 181, 186, 245, 271, 277, 311, 369, 402, 419, 434, 484.

Pi Durable gets one sentence (L31). The design then relies on these terms without defining them:

- "sleeps on a signal" / signal-sleep;
- "harness observations";
- "task graph";
- "harness registry";
- "Durable document";
- `beforeTool` and `beforeProviderRequest`;
- `onWake` and `onReport`;
- deferred tools and `tool_search`;
- `task_outdated` and the `task_faulted` breaker;
- `defineExtension({...})`;
- "evictable hosts".

The approval flow, wakes, surface persistence and hot reload all depend on these terms. The reader can't tell how an approval pauses and resumes work, or how a "document" differs from an extension DB (L326 vs L402).

**Fix:** a glossary, or a link to the Pi Durable docs.

### 🟡 CO-2: Two approval mechanisms are described back to back, and it isn't clear which applies

**Lines:** §6.4, L267–279.

The "Grants" bullets have a `beforeTool` hook sleeping on a signal, with arguments frozen at approval. The next block has a `NeedsApproval` host error, Rust-scoped grants and "no need to trust JS to freeze anything". It is unclear whether the first is superseded, covers a different case, or is only the UX layer.

### 🟡 CO-3: How manifest grants and runtime approvals interact is unstated

**Lines:** L269–277, L466.

The doc doesn't say:

- whether an extension can receive, at runtime, a capability outside its approved manifest;
- whether that is denied outright;
- whether `NeedsApproval` applies only to the core principal.

The answer is central to §7's malicious-extension control.

### 🟡 CO-4: Spike 0.4's purpose contradicts itself

**Lines:** L83, L409, L536.

- L83: Express is the on-device default, "subject to spike 0.4".
- L409: Express is the on-device default, and 0.4 picks the *cloud* format.
- L536: 0.4 measures Gemma 4 E2B on device.

### 🟡 CO-5: Built-in extensions are needed before the extension SDK exists

**Lines:** L425, L540–548.

Built-ins (file tools, router policy, skills loader) use only the public SDK. But Phases 1–2 need file tools and router policy, while the SDK arrives in Phase 3.

### 🟡 CO-6: "No code from the current PiDroid" contradicts "port as code"

**Lines:** L5, L571–586, L175.

**Fix:** clarify that the branch starts empty and selected code is copied in later.

### 🟡 CO-7: `pi-codemode`'s "replay contract" is never defined

**Lines:** L187, L222, L512.

The contract is a pass/fail criterion for the engine choice, but the doc never says what it requires: clock, RNG, journaled results, ordering.

### 🟡 CO-8: A2UI concepts are used without definition

**Lines:** L39, L167, L283, L398–404.

Undefined terms:

- surface (persistent vs inline);
- catalog, Basic Catalog, catalog components, catalog templates;
- `action` events vs `functionCall`s;
- data-model updates.

The UI model, the extension format and the approval-spoofing defence all depend on them.

### 🟢 CO-9: Spike numbering is implied, not stated

**Lines:** L79, 83, 87, 187, 236, 345, 531–536.

§11 numbers the spikes 1–4, but earlier text cites them as "0.N". L345 refers to its spike with no number.

### 🟢 CO-10: Cross-references point to subsections that don't exist

**Lines:** L58, L60.

"§9.4" points to item 4 of a list in §9. "§12" points to a single risk-table row.

### 🟢 CO-11: "The user" means two different people, and "my call" has no named author

**Lines:** L89, 110, 177, 606–634.

"The user" means both the stakeholder and the app's end user. "My call" never says whose call it is.

### 🟢 CO-12: Unexpanded or project-specific terms

**Lines:** L143, 175, 208, 366–367, 466, 471, 272.

UIDT, Task-Manager "Stop", LLRT, `keep=0`, "generation", "vault", `extension_pins`, "the current permission gate".

### 🟢 CO-13: External sources have no links

**Lines:** L31–32, 45, 77, 83, 87.

Pi Durable, A2UI 1.0, agentskills.io, the Express latency write-up and the RAM source all lack URLs.

### 🟢 CO-14: The A2UI maturity claim is inconsistent

**Lines:** L32 vs L563.

**Fix:** state that the protocol is 1.0 while the SDK and renderer packages are 0.x.

### 🟢 CO-15: Egress tokens vs extension model access is unclear

**Lines:** L262, L314.

`model:` is a capability, but egress tokens are "unusable from extension principals". The doc doesn't say whether extensions can reach cloud models.

### 🟢 CO-16: Editorial

**Lines:** L210, L385.

The §6.2 table row label is overloaded. The model-picks list ends with a stray ";".
