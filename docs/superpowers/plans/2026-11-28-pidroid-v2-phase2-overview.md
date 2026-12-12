# PiDroid v2 Phase 2 (Extensions and Code Execution): Plan Split

- **Date:** 2026-11-28
- **Spec:** [`2026-11-24-pidroid-v2-architecture-design.md`](../specs/2026-11-24-pidroid-v2-architecture-design.md), §11 Phase 2, with §7.2, §7.3, §7.7, §7.8, §7.10 and §8.
- **Owner decisions:** [OD-n](../decisions/2026-11-24-pidroid-v2-owner-decisions.md), mainly OD-7, OD-8, OD-13, OD-14, OD-21, OD-23, OD-28.
- **Capability redesign:** still deferred by the owner (1a Ruling O8; [exploration](../specs/2026-11-25-capability-permissions-exploration.md)). No plan here changes the grant model; each one reuses the 1a broker.

Phase 2 holds five subsystems. Each plan below produces working, testable software on its own. Each plan gets its own full plan document, written when the previous one is done, against the code as it stands then.

## Order and scope

| Plan | Name | Depends on |
|---|---|---|
| **2a** | Extension loader and install (plus every Phase 1 entry condition) | Phase 1 |
| **2b** | Sandbox runtime and extension tests (completes the authoring loop, re-tests on version change) | 2a |
| **2c** | Codemode | 2b (the sandbox runtime) |
| **2d** | Skills built-in | 2a only for the docs; can run in parallel with 2b/2c |
| **2e** | mcp-http built-in | 2a only for the docs; can run in parallel with 2b/2c |

Recommended order: 2a, 2b, 2c, 2d, 2e. 2d and 2e are independent of 2b and 2c and can be moved earlier if the owner wants skills or MCP sooner.

### 2a: Extension loader and install

The **Phase 1 entry conditions land first in 2a**, before any untrusted extension JS runs. Each task that lands one says so, and the plan's last task checks that all of them are closed. They are:

- leases bound in Rust (1a);
- extension identity bound in Rust (1d T1);
- the fetch `pidroidCall` key (1d);
- the mount-wide notice grants (1d Task 15, 1c-R13);
- the media body table (1d-R34);
- the awake-time cap (1b);
- the `BadResult` wakelock renewal (1b);
- concurrent `/shared` reads (1b).

Then 2a builds the extension path without tests:

- **On-device TypeScript** with `oxc`, and a Rust module loader on rquickjs's `Resolver`/`Loader`. The loader has an import map: the bundle's own Pi Durable, pi-schema, chord and `@a2ui/agent` instances, following pi-coding-agent's `VIRTUAL_MODULES` pattern. It gives each extension its own `pidroid:*` instances, and caches transpiled code by content hash.
- **The final `pidroid` manifest:** `extensions`, `capabilities` (the provisional 1d format, made final), `toolViews` and `test`.
- **A `propose_extension` built-in tool.** The agent drafts under `/workspace/ext-drafts/<name>` and calls it. Rust snapshots and hashes the draft, then builds a trusted Inbox card. The card shows the description, the declared capabilities with a diff from the previous version, the source diff, and "Tests: not run" until 2b.
- **On Install,** Rust copies exactly the snapshot to `/extensions/<name>/<version>`, pins its hash in `policy.db` and hot-loads it.
- **Settings → Extensions:** enable, disable and roll back. Every version is kept.
- **Load failures:** a load error, or a CPU or heap trip, turns that extension off with an Inbox notice, never a boot loop.
- **Tool views** of installed versions reach the conversation view.
- **Agent docs** (`extensions.md` and the example) describe the real flow.

After 2a the agent can write an extension, the user can review and install it, and its tools work in the next turn, with no rebuild (spec §4 target "No rebuild to add an extension").

### 2b: Sandbox runtime and extension tests

- **`SandboxRuntime`** (spec §6.3, §7.8) is a second rquickjs runtime on its own thread, with its own heap cap and CPU interrupt. Its only host functions are the ones Rust installs for the run, so it holds zero capabilities by construction (exploration §4.6).
- **Extension tests** run the `pidroid.test` entry there, against the **real bundled Pi Durable** (the same import map as 2a), with mocked `pidroid:*` modules and an in-memory or temporary storage and env. The runner is upstream's own test style: Durable's `MemoryStorage`, and the conformance helpers where they fit.
- **Results reach the 2a install card.** The authoring loop of spec §7.10 is then complete:
  1. draft;
  2. transpile;
  3. test in the sandbox;
  4. card with test results;
  5. snapshot install.
- **Re-tests on version change** (spec §7.7):
  - at start-up, Rust compares the stored bundled Durable and `pidroid:*` versions with the running ones;
  - when they differ, it re-runs every installed extension's tests and disables the failures with an Inbox notice;
  - extensions waiting for their re-test stay unregistered, without blocking `resume()`;
  - an Inbox action aborts a disabled extension's blocked tasks.
- **First real exercise:** upgrading the Pi packages from 1.6.1 to 1.7.0. Their published diff is one usage field (`imageOutput`); see the Owner questions in the [2a plan](2026-11-28-pidroid-v2-phase2a-extension-loader.md#owner-questions).
- **Entry criterion (§7.8):** a reference extension's test suite runs in the sandbox within 10 s on the emulator, and that run is recorded for the Pixel.
- **The spec's authoring-loop test** (§10 targets) lives here.

### 2c: Codemode

Codemode uses upstream's `createCodemodeExtension` (pi-durable `/codemode`) on the 2b sandbox runtime. Upstream 1.7.0 changes the option analysis of spec §7.8:

- `@earendil-works/pi-codemode`'s `RemoteCodemodeSandbox` keeps the session-side journal, the fingerprint and deterministic replay unmodified.
- It talks to its VM through a plain-data protocol: `VmStartData`, plus `exchange()` messages (`dist/runtime/remote.d.ts`, `dist/runtime/protocol.d.ts`).
- The VM side is upstream's `prelude-source.js` evaluated in a QuickJS VM.

So PiDroid can run upstream's prelude in its native sandbox runtime (no WebAssembly) behind a small `CodemodeRemote` adapter. That gives option A's unmodified replay semantics at option B's speed and with B's single sandbox stack. 2c opens with a spike task that checks the deterministic-mode requirements on native QuickJS: a virtual clock, seeded randomness, no `WeakRef`, the VM fingerprint and the interrupt budget. The spike picks this "A′" or the spec's option B; see the Owner questions in the [2a plan](2026-11-28-pidroid-v2-phase2a-extension-loader.md#owner-questions).

The entry criterion (§7.8) is a codemode script that replays correctly after a kill while the agent runtime stays responsive. Other parts:

- nested calls fail with `CapabilityRequired` and never park (§7.3 step 7);
- a codemode tool view;
- codemode is the default for chaining tools on cloud models (§7.8);
- `docs/codemode.md` loses its Phase 2 note.

### 2d: Skills built-in

agentskills.io `SKILL.md` directories under `/files/skills`, indexed into a prompt section (names and descriptions). Bodies are loaded on demand with the upstream `read` tool. Explicit invocation is an app action in the composer. Skill files grant nothing (spec §7.7). The plan reuses pi-coding-agent 1.7.0's format and rules rather than PiDroid's own:

- `formatSkillsForPrompt` (Agent Skills XML);
- the frontmatter fields and their validation warnings;
- the discovery rules of `loadSkillsFromDir`.

Discovery itself is rewritten over the `ExecutionEnv`, since upstream's loader uses Node `fs` (`dist/core/skills.js`, `docs/skills.md`). The built-in skills under `/resources/skills` (1d) are listed the same way, and `docs/skills.md` loses its Phase 2 note.

### 2e: mcp-http built-in

MCP over Streamable HTTP, on `@earendil-works/pi-mcp` 1.7.0. Its `McpClient` and `StreamableHttpTransport` speak MCP `2025-11-25` and accept an injected `fetch`. That `fetch` goes through Rust egress (grants, SSRF filter, redirect checks).

- **Servers** are configured in trusted Settings, with static tokens through the generic secret binding (spec §7.3 Secrets; MCP OAuth is Later).
- **Each tool is its own capability,** `mcp:<server>/<tool>`, `ask` unless the server marks it `readOnlyHint` (spec §7.3 table).
- **Upstream helpers:**
  - tool naming with `createMcpToolName` (`mcp__<server>__<tool>`);
  - results through `toMcpModelContent` and `limitMcpContent`;
  - each server as a Durable `Extension.namespace` with deferred tools and `tool_search`, as pi-coding-agent 1.7.0's own MCP extension does (`dist/extensions/mcp/`).
- **Node shims** pi-mcp needs on QuickJS (spec §14): `Buffer`, `createHash`, and stubbed stdio imports.

## Cross-plan rules

- **CLAUDE.md applies to every plan:** check upstream before building, the dependency policy, and no migration code (each stored-format change bumps its version and refuses older data).
- **No plan widens the capability model.** Install, enable and rollback are core-only trusted-UI actions (spec §7.3, "core-only"); extensions get no new capability.
- **Grants stay runtime-wide** (spec §7.3, "No per-extension enforcement"). Per-extension names are for audit and the advisory layer later (OD-14).
