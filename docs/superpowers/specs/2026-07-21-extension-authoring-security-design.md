---

# Agent Extension Authoring — Security Design

**Date:** 2026-07-21
**Status:** Draft
**Amended (2026-07-23):** The "QuickJS `javascript` tool is OPFS-excluded / layer 3" framing in §3 and §10.2–10.3 is **superseded** for the *tool*: the `javascript` tool now shares the agent's layer-2 file access (backed by the same `LayerDispatcher`). The QuickJS **engine** remains the intended isolation primitive for untrusted *extensions* (v2, §10.3), which will inject a narrower capability at that call site. See `docs/superpowers/decisions/2026-07-23-js-tool-layer2-fs-access.md`.

---

## 1. Goal

Let the Pi agent author and install its own extensions — the upstream "pi enhances itself" ethos — using its **normal file tools plus a `/reload` command**, with **no bespoke `install_extension` tool**, while wrapping the whole flow in containment that upstream pi does not have.

The organizing principle of this document is a single reframe:

> The worker — agent + extensions + session data — is **one trust domain**. The security boundary is the **Rust process** around it. We do not try to keep a prompt-injected agent from reaching extension code (that is the feature); we make sure that even a fully compromised worker cannot reach device files outside the app sandbox, cannot read credentials, and can only exfiltrate to hosts the user already trusts with their data.

Everything below follows from taking that boundary seriously and making each thing the agent can persistently grant itself **small, legible, and enforced**.

---

## 2. Why upstream needs no install tool, and why PiDroid did

**Upstream pi.** The agent writes a plain `.ts` file into `~/.pi/agent/extensions/` with its ordinary `write` tool (jiti loads TypeScript with no build step) and `/reload` (or `ctx.reload()`) activates it. "Install" = write + reload. The trust model is entirely social: *"extensions run with your full permissions; only install from sources you trust."* There is no technical containment.

**Why that breaks in PiDroid.** Three upstream assumptions do not hold:

1. **The write tool cannot reach the extensions directory.** Agent file tools route through Tauri `fs_bridge` into the app sandbox (`app_data_dir/workspace`). Extensions live in OPFS at `/home/user/.pi/resources/extensions/*.js`, served by the JS-side `OpfsDriver`. `fs_bridge.rs` **hard-refuses JS-only mounts**: `DriverHandle::Js { .. } => Err("path under JS-only mount '…'; this Rust command cannot serve it")`. So the agent physically cannot `write` an extension today.
2. **There is no `/reload`.** It is documented as deferred in [`docs/architecture/slash-commands.md`](../../architecture/slash-commands.md).
3. **Format + approval gaps.** PiDroid loads a pre-built CJS bundle through a `new Function` shim (no jiti); and PiDroid's security is enforced in Rust on the `fs_bridge` path, which an OPFS write bypasses entirely.

One tempting way to bridge this is a dedicated `install_extension` tool that bundles write + reload + approval into a single RPC — but such a tool only works by **tunneling around** the layer-2 policy exclusion (below). This design deliberately rejects that tunnel and instead makes the upstream write + reload flow work directly.

---

## 3. Background: the mount registry and the `js:opfs` exclusion (current state)

PiDroid unifies three filesystem layers under one mount table:

- **Layer 1** — pi-coding-agent's internal **sync** I/O (`node-fs` stub → `OpfsDriver`).
- **Layer 2** — the agent's **file tools** (`execution-env-adapter` → `invoke("fs_read_file" | …)`).
- **Layer 3** — the **QuickJS `javascript` tool**'s `fs.*` (`js-engine/host-api.ts` → same `fs_*` commands).

Mounts (registered in `src-tauri/src/lib.rs`, frozen post-boot):

| Prefix | Driver | Authority |
|---|---|---|
| `/` | `SandboxDriver` (Rust) | Rust, sandboxed to `app_data_dir/workspace` |
| `/assets/pi-coding-agent` | `BundledResourcesDriver` (Rust) | Rust, read-only |
| `/home/user/.pi` | `register_js("opfs", READ_WRITE)` | **JS-side** `OpfsDriver` (Rust records the mapping only) |

`LayerDispatchPolicy` (`src/agent/mount/layer-policy.ts`) allowlists driver kinds **per layer**. Both `layer2V1()` and `layer3V1()` allow `{sandbox, bundled_resources, js:memfs}` and **exclude `js:opfs`**. Result: neither the agent's file tools nor the QuickJS tool can read or write any OPFS path. Only layer 1 (pi's internal sync access) reaches OPFS.

**Why the exclusion exists (spec §7.4 of the mount design).** One mount prefix mixes wildly different sensitivities:

| Path | Contents | Risk if agent-reachable |
|---|---|---|
| `/home/user/.pi/agent/sessions/*.jsonl` | Full conversation history | **High** — prompt-injection exfiltration; cross-session mixing |
| `/home/user/.pi/extensions/.approvals.json` | Approval ledger | **Critical (write)** — forge approvals, defeat the gate |
| `/home/user/.pi/resources/extensions/*.js` | Extension bundles | **Critical (write)** — arbitrary code execution at reload |
| `/home/user/.pi/settings/*.json` | Provider/model/UI prefs | Modest |
| `/home/user/.pi/models.json` | Cached model list | Low (public) |

Blanket deny was the correct v1 posture. This design **replaces the blanket deny with per-category, per-mount policy** so that agent-modifiable *code* can be reachable (with approval) while sessions and the ledger stay unreachable.

---

## 4. The security model

### 4.1 One trust domain, boundary in Rust

The worker realm already runs pi-coding-agent, all extensions, and holds live session state with full sync OPFS access. Attempting to make "the agent may edit extensions but extensions may not see sensitive data" is **self-contradictory**: extensions run in that realm, and upstream's API *deliberately* hands them `ctx.sessionManager`. Approving an extension is, transitively, approving everything the worker can do.

So we stop trying to draw the boundary *inside* the worker and draw it *around* the worker:

- **Filesystem:** `fs_bridge` (Rust) confines all Rust-served I/O to `app_data_dir/workspace`; credentials (`.stronghold/`, `.vault-salt`) live outside that sandbox and are unreachable from any JS layer.
- **Egress:** every network path out of the worker is Rust-proxied and gated. Two exist: (1) `globalThis.fetch = llmFetch` → the Rust LLM proxy → provider hosts; (2) the QuickJS `javascript` tool's WHATWG `fetch` (`src/agent/js-engine/net-host-api.ts` + `guest/fetch.ts`) → `src-tauri/src/net_fetch.rs`. The latter is gated **per origin** by the implemented `network_fetch` approval scope (reusing `ApprovalStore`), checked at the initial origin **and at every redirect hop** (`fetch_with_approval`); only `http`/`https` are allowed, and cross-origin redirects strip `Authorization`/`Cookie`. This is the durable egress control — the worst-case exfiltration destination is a provider host the user already trusts, or an origin the user has explicitly approved.
- **Credentials:** Stronghold, Rust-managed, never in OPFS.
- **Approval state:** must be Rust-owned (§ 8) so the worker cannot forge it.

Under this framing, a fully compromised worker — injected agent, malicious extension, or both — still cannot touch device files outside the sandbox, cannot read credentials, and can only exfiltrate to allowlisted provider hosts. That is a real containment property and the load-bearing part of the model.

### 4.2 What an install approval actually grants

Given § 4.1, the honest meaning of approving an extension is **not** "I have audited this code." Nobody audits an agent-authored JS bundle on a phone screen, and (§ 9) the source may be tainted anyway. The meaning is:

> "I grant the agent a **bounded, enforced, persistent capability** inside its own trust domain."

Therefore the review that scales is **reviewing capabilities, not code** (§ 7). The approval sheet shows *what the extension may do* (e.g. "read all session history, network access"), which a human can evaluate in seconds, not a source diff.

---

## 5. Data categorization

Split the single `/home/user/.pi` mount into **sub-prefix mounts by sensitivity**, so each category carries its own policy. Upstream-pinned paths (`SessionManager`, `SettingsManager`) stay physically where upstream writes them; granularity comes from **longest-prefix mount matching**, not from relocating files — except the approval ledger, which must move (§ 8).

| Category | Path(s) | Layer-2 read | Layer-2 write |
|---|---|---|---|
| Agent-modifiable code | `resources/extensions`, `resources/skills`, `resources/prompts`, `resources/AGENTS.md` | allow | **allow + approval** |
| Conversation state | `agent/sessions/**` | **deny** | **deny** |
| Config | `settings/**` | allow | allow + approval |
| Caches / public | `models.json`, `/assets/pi-coding-agent` | allow | deny |
| Security state | approval ledger | **not JS-visible at all** (moved to Rust, § 8) | — |
| Credentials | Stronghold (`app_data_dir`) | n/a (outside OPFS) | n/a |

Default cross-session history stays denied at the *filesystem* layer; extensions that legitimately need history get it through the **capability-gated `ctx` API** (§ 7), never raw file access — which is monitorable and scopeable in a way direct reads are not.

---

## 6. Per-mount policies, not per-kind

A distinct `js:opfs-extensions` **driver kind** would gain nothing — it would be the same `OpfsDriver` class instantiated at a second prefix; the "kind" is only a label `LayerDispatchPolicy` happens to key on. Instead:

- Register the category prefixes above as **separate mounts**, each backed by an `OpfsDriver` instance (same class, different prefix).
- **Key layer policy on the mount entry**, carrying per-mount `read` / `write` / `requiresApproval` attributes, rather than on a kind string. (The mount design listed "per-mount capability overrides" as a v1 non-goal; we are lifting that restriction deliberately.)

The `kind` string then returns to meaning "which driver implementation," which is what it should mean. Write-with-approval on a mount is enforced in the **worker's layer-2 dispatch** (or a driver wrapper) — **not** in Rust, because under the disjoint-authority design Rust never sees JS-mount traffic. The gate pops an approval sheet on the write itself, so no separate install tool is needed to carry the approval.

---

## 7. Capability model

### 7.1 Manifest + wrapper enforcement

Extensions declare the capabilities they need; the host grants only those. The enforcement point already exists: **`wrapPiForExtension`** (`src/agent/extension-host.ts`) wraps every extension's `ExtensionAPI` before the factory runs.

- A manifest (e.g. a `pidroid` block in a sidecar, or a leading structured comment in the bundle) declares needs from a fixed vocabulary — for example: `events:current-session`, `sessions:all` (cross-session history), `network`, `ui`, `register-tool`, `register-command`.
- `wrapPiForExtension` places on `ctx` / `pi` **only** the declared capabilities. Undeclared ones are simply absent — `ctx.sessionManager` is scoped to the current session unless `sessions:all` is granted; no `network` capability means no host-provided fetch surface; etc.
- Default (empty manifest) = current-session events only. This directly answers the old-session-exfiltration concern: broad history is an **opt-in, approved** capability, not an ambient default.

### 7.2 The honest limit of wrapper enforcement

The CJS shim runs bundles via `new Function("module","exports",source)` in the **worker main realm**, which shares globals. The wrapper is enforceable against **honest-but-buggy** code (an extension that forgets to declare a capability fails visibly) and stops naive malicious code, but a **deliberately** malicious bundle can ignore `ctx` and reach ambient globals (e.g. `navigator.storage`), or climb the intrinsic ladder (`({}).constructor.constructor("return globalThis")()`) past any shadowing. **Wrapper enforcement is a guardrail in v1, not a boundary.** The boundary is Rust (§ 4.1); true in-realm capability *enforcement* is the v2 isolation work (§ 10).

---

## 8. Approval ledger: Rust-owned and pinned

The approval ledger currently lives at `/home/user/.pi/extensions/.approvals.json` — in OPFS, writable by any JS in the worker. That makes the entire approval gate **forgeable** and must change.

- **Move the ledger into Rust-owned state** under `app_data_dir`, owned by `approval_policy.rs`, **never mounted into any JS-visible layer**. `ApprovalStore` already exists with `Once`/`Session`/`Project` lifetimes, prefix matching, request→grant→check, and scopes including `write_extensions` and `write_approvals` — the vocabulary is already there.
- **Content-hash pinning.** An approval binds `(content hash, granted capabilities)`. The extension loader verifies the bundle's hash at load time and **refuses to load an unapproved or modified bundle**. This closes the taint-laundering attack (§ 9): an untrusted session that overwrites an approved bundle in place invalidates the hash, so the tampered bundle will not load. (A fully compromised worker could skip the check, but the realistic attacker — a prompt-injected *agent* using its write tools — cannot forge the Rust-side grant.)

---

## 9. Provenance, not a clean room

A useful authoring session must read the web (npm READMEs, GitHub code, docs) and the project's own files — all attacker-influenceable, and precisely the canonical prompt-injection corpus. So we **cannot** guarantee clean extension source, and a domain allowlist on authoring buys little (GitHub and npm host arbitrary attacker content by design).

The consequence, already baked into § 4.2 and § 7: the load-bearing control is the **bounded, enforced capability grant at install**, not source trust. Provenance is handled as **labeling, not enforcement**:

- Sessions record what they were exposed to (web access, cross-session artifacts).
- The install approval sheet surfaces provenance alongside the capability list.

**Not committed in this design:** a "strict authoring mode" (e.g. network-disabled authoring sessions) is recorded as a **possible future idea only** — see § 14. v1 and v2 do not depend on it.

**Residual, accepted:** trusted code still *processes* untrusted data at runtime (a memory extension that summarizes sessions is a confused-deputy surface). Provenance controls who wrote the code, not how it behaves on hostile input; the Rust egress allowlist is the final backstop.

---

## 10. Isolation roadmap: where extension code runs

### 10.1 v1 — worker main realm (status quo) + guardrails

Keep loading extensions via the `new Function` shim in the worker realm. Harden with:

- **Global shadowing (tier-1 guardrail).** Pass `undefined` for ambient globals (`navigator`, `self`, `globalThis`, `caches`, `fetch`, `WebSocket`, `XMLHttpRequest`, …) as extra `new Function` parameters, and/or wrap the source in a `with(scopeProxy)` whose `has` traps all free identifiers. Turns capability violations by honest code into immediate, loud errors. **Documented as a guardrail, not a wall** (§ 7.2).
- **Capability manifest + wrapper enforcement** (§ 7).
- **Rust boundary** (§ 4.1) as the actual containment.

### 10.2 Why not run extensions in the QuickJS sandbox in v1

We already operate a strong isolation primitive — the QuickJS `javascript` tool (`js-engine/`): a per-`exec()` runtime with **zero ambient access**, capabilities injected only as host functions. It is tempting to reuse it for extensions. We should not, in v1, for concrete reasons:

- **Boundary shape mismatch.** The QuickJS host surface today is **six request/response methods** (`readFile`, `writeFile`, `readDir`, `stat`, `mkdir`, `exists`), serializable in/out, async via a deferred-promise bridge. The `ExtensionAPI` is **bidirectional, callback-heavy, and long-lived**: the host calls registered handlers (`pi.on`), the LLM invokes `registerTool` `execute` callbacks, `ctx.ui.confirm/select/input` round-trip to the host UI, `ctx.sessionManager` is a live object, and extensions build A2UI **widget trees** returned from renderers. Measured across the 12 default extensions: `ctx.ui` (41 uses), `ctx.sessionManager` (7), `registerCommand` (7), `registerTool` (4), `pi.on` (4), plus `appendEntry`, `sendMessage`, message renderers.
- **No marshaling for any of that exists.** Running extensions in QuickJS means building a full bidirectional RPC/proxy layer for the entire `ExtensionAPI` (live `ctx` proxies, event dispatch into the guest, dialog round-trips, widget-tree serialization) — **larger** than a separate-worker approach, because QuickJS has no structured clone and needs manual handle management plus the deferred-promise bridge for every async hop.
- **Lifecycle mismatch.** The QuickJS runtime is created fresh **per `exec()` and torn down**; extensions need a session-long runtime holding registered handlers.
- **Regression.** Until that layer exists, **every default extension breaks** (they all use `ctx.ui` / `sessionManager` / `registerTool` / `registerCommand`).

### 10.3 v2 — enforced capabilities via QuickJS

The v2 target that turns *declared* capabilities into *enforced* ones is **extensions-in-QuickJS**, with the js-tool as the reference implementation. A key subtlety justifies QuickJS over the seemingly-simpler separate-Worker option:

> A plain separate `Worker` is **same-origin** — it can call `navigator.storage.getDirectory()` and read session JSONLs directly. It does **not** contain the primary OPFS-exfiltration threat without extra measures. QuickJS **does**: the guest has no ambient OPFS, network, or DOM, so a capability exists only if injected as a host function.

The js-tool's own `fetch` is a working demonstration of the target shape: the guest has no ambient network, so `fetch` exists only because the host injects it (`net-host-api.ts`), and even then every request is gated per origin in Rust (`net_fetch.rs`, § 4.1). That is exactly "a declared capability, enforced by construction and mediated by the host" — the model v2 generalizes from one host function to the whole `ExtensionAPI`.

So QuickJS is the principled endpoint for enforced capabilities; it is simply expensive (the marshaling layer of § 10.2) and thus scoped as v2, not v1. SES/`Compartment` in the shared realm is a possible intermediate, gated on a compatibility spike against the worker's many shims.

---

## 11. Extension authoring & install flow (target)

1. **Author.** The agent writes/reads/edits bundles with its **normal file tools**, now permitted on the `resources/extensions` mount (§ 5–6), each write approval-gated in the worker's layer-2 dispatch. Iteration on existing extensions works too — not just one-shot install.
2. **Declare.** The bundle (or sidecar) carries a capability manifest (§ 7).
3. **Approve.** On write to an extension path, the approval sheet shows extension name + **requested capabilities** + provenance (§ 9), and records a hash+capability-pinned grant in the Rust ledger (§ 8).
4. **Activate.** `/reload` (to be implemented) re-reads the resources dir and re-binds the running session's extension runner (refreshing `OPFSResourceLoader`'s extension list, then re-binding the running `AgentSession`). The loader verifies each bundle's hash against the ledger and refuses unpinned/modified bundles.

**Deliberately not built:** a dedicated `install_extension` tool or RPC command. Installation is the agent's ordinary `write` plus `/reload`; the approval lives on the write (§ 6) and the activation lives in `/reload`, so no bespoke install surface — and no tunnel around the layer-2 policy — is introduced.

---

## 12. Threat model & explicitly accepted risks

- **Inside the domain, cross-session isolation collapses** for an extension granted `sessions:all`: it can read every session for this app. Accepted; gated behind an explicit capability + approval.
- **Session content can flow to any allowlisted provider** the agent is using, even one the user did not intend for that data. Accepted; bounded by the egress allowlist.
- **Confused deputy:** trusted extension code processing hostile session/web content can be manipulated at runtime (§ 9). Accepted; egress is the backstop.
- **Malicious bundle escaping the wrapper** in v1 (§ 7.2). Accepted for v1 because the Rust boundary caps the blast radius (no device fs, no credentials, egress only to the LLM proxy and user-approved origins); v2 isolation (§ 10.3) closes it.
- **Prerequisite to verify, not assume:** ambient worker `WebSocket` / `XMLHttpRequest` (and any other non-proxied network global) must be CSP-blocked so the **only** egress paths are the two Rust-proxied, gated ones in § 4.1. Audit before relying on that boundary.

---

## 13. Alignment with, and divergence from, upstream

**Aligned (ethos).** Pi authors and installs its own extensions via ordinary tools + `/reload`. We keep that flow intact; nothing here changes the `ExtensionAPI` contract or how an extension is written.

**Stronger (containment).** Upstream has no modes, no pinning, and no egress limit — a prompt-injected desktop pi can read `~/.ssh` and POST it anywhere. PiDroid wraps the same self-modification in a Rust cage: fs sandbox, egress allowlist, Stronghold, Rust-owned pinned approvals.

**Divergence (cost of the boundary).** Some upstream extension patterns that assume full machine + arbitrary-host network access — out-of-project file watchers, webhooks to arbitrary hosts — are capability-limited in PiDroid by design. State this so it is not mistaken for a bug. (`pi.exec` is separately already non-functional post-bash-retirement; orthogonal to this design.)

---

## 14. Roadmap

**v1 (this design, implementable):**
- Split `/home/user/.pi` into per-category sub-prefix mounts (§ 5); per-mount policies with write-approval (§ 6).
- Move the approval ledger to Rust-owned, hash+capability-pinned state (§ 8).
- Capability manifest + `wrapPiForExtension` enforcement (§ 7) + global shadowing (§ 10.1).
- Implement `/reload` (§ 11); permit agent file tools on the extensions mount.
- Provenance labeling on sessions + install sheet (§ 9).

**v2 (enforced capabilities):**
- Extensions-in-QuickJS with a full `ExtensionAPI` marshaling layer (§ 10.3), making declared capabilities physically enforced.

**Uncommitted future ideas (not depended on):**
- Strict (network-disabled) authoring mode (§ 9).
- SES/`Compartment` intermediate isolation (§ 10.3).
- Per-project persistent approvals (`ApprovalLifetime::Project` is currently treated as `Session`).

---

## 15. Open questions

1. **Manifest format & vocabulary.** Sidecar file vs leading structured comment; the exact capability enum and how coarse/fine it should be (e.g. is `network` a single capability, or should an extension's network capability compose with the existing per-origin `network_fetch` approval scope so each origin is still approved individually?).
2. **Write-approval enforcement point.** Layer-2 dispatch vs an `OpfsDriver` wrapper — which is the cleaner home for "write requires approval on this mount," given the gate lives worker-side.
3. **Hash pinning mechanics.** Hash algorithm, when it is computed (at approval vs at write), and how `/reload` surfaces a hash-mismatch refusal to the user vs silently skipping.
4. **`/reload` mid-session safety.** Confirm re-bind is safe while idle; guard against reload during an active turn.
5. **Capability-to-`ctx` mapping.** Precisely which `ExtensionAPI`/`ctx` members each capability toggles, and sensible defaults for the empty manifest.

---

## 16. Testing considerations

Per the three-layer policy in [`docs/dev/test-infrastructure.md`](../../dev/test-infrastructure.md):

- **Unit (vitest):** per-mount policy dispatch (allow/deny/approval per category); capability-manifest → `ctx`-surface mapping in `wrapPiForExtension`; hash-pin verify/refuse logic; ledger request→grant→check with the new scopes.
- **Playwright E2E:** author-write-approve-reload happy path (mock LLM writes a minimal bundle); deny path (no activation); capability sheet contents.
- **Android emulator (mandatory for worker-side changes):** real OPFS write + `/reload` re-bind + `new Function` load under CSP; hash-mismatch refusal; approval round-trip over real Tauri IPC; global-shadowing behavior in the real WebView.
- **Journey:** install an extension, navigate away and back, confirm the new command is live (session-survival of the re-bound runner).

Android tests must target the current emulator suite (the former bash-based Android target was retired along with the bash tool).

---

## 17. Resolutions (2026-07-21)

Decisions closing the § 15 open questions and fixing the v1 build shape. These are binding for the implementation plans.

### 17.1 Build phasing

v1 ships as **four dependency-ordered phases**, each its own implementation plan → TDD → review → PR:

1. **Mounts & write-gate.** Split `/home/user/.pi` into per-category sub-prefix mounts (§ 5); add per-mount `read` / `write` / `requiresApproval` attributes to the mount snapshot and layer policy (§ 6); enable **layer-2 dispatch to the JS `OpfsDriver`** (today layer 2 invokes Rust `fs_*` directly and Rust hard-refuses JS-only mounts, so the agent physically cannot reach OPFS — this phase adds the async JS-dispatch path); gate writes to the extensions mount with a worker-side approval sheet. Ledger stays where it is (OPFS) at end of this phase; pinning arrives in phase 2.
2. **Rust-owned pinned ledger.** Move the approval ledger out of OPFS into Rust-owned state under `app_data_dir`, owned by `approval_policy.rs`, never JS-mounted (§ 8). An approval binds `(content hash, granted capabilities)`. `OPFSResourceLoader` verifies each bundle's hash at load and refuses unpinned/modified bundles.
3. **Capabilities.** Manifest parsing (§ 17.3), `wrapPiForExtension` capability scoping (§ 17.4), and global shadowing (§ 10.1). Capability set is recorded on the phase-2 grant so the install sheet (phase 4) can show it.
4. **Activation & provenance.** Implement `/reload` (§ 11) with a mid-turn guard (§ 17.5); the install/approval sheet surfaces requested capabilities + provenance labeling (§ 9).

### 17.2 Manifest format (closes § 15.1 format)

**Leading structured comment** in the single `.js` bundle, not a sidecar. Rationale: preserves upstream's write-one-file flow (the agent authors one bundle with its `write` tool), keeps the artifact self-contained, and the content hash (§ 8) covers the manifest automatically with no second file to pin. A sidecar would mean two writes to approve and a two-file hash. The block is a fixed marker followed by a JSON object, near the top of the file, e.g.:

```js
/* @pidroid-manifest
{ "name": "memory", "capabilities": ["sessions:all", "network"] }
*/
```

Parsing is a plain marker scan + `JSON.parse`; a missing/malformed manifest = empty manifest = default capabilities (§ 17.4).

### 17.3 Capability vocabulary & `network` composition (closes § 15.1 vocabulary)

Fixed v1 vocabulary:

| Capability | Grants | Default? |
|---|---|---|
| `events:current-session` | `pi.on(...)` for the current session only | **yes** (implicit) |
| `sessions:all` | `ctx.sessionManager` scoped to **all** sessions (cross-session history) | no |
| `network` | host-provided fetch surface exists at all | no |
| `ui` | `ctx.ui.confirm/select/input` dialog round-trips | no |
| `register-tool` | `registerTool` | no |
| `register-command` | `registerCommand` | no |

**`network` composes with per-origin approval.** Declaring `network` only makes the fetch surface *present*; every origin still passes the existing per-origin `network_fetch` `ApprovalStore` gate at runtime (§ 4.1). Two gates: capability to have `fetch` at all, per-origin to reach a specific host. No blanket-network option.

### 17.4 Capability → `ctx` mapping & empty-manifest default (closes § 15.5)

- **Empty / missing manifest** = `events:current-session` only. `ctx.sessionManager` is present but scoped to the current session; no `network`, no `ui` dialogs, no `registerTool` / `registerCommand`. This makes broad history an opt-in, approved capability rather than an ambient default (§ 7.1).
- `wrapPiForExtension` (already the wrap point) reads the parsed manifest and **places on `ctx` / `pi` only the declared members**; undeclared members are absent (honest-but-buggy code fails loudly — § 7.2). The A2UI tree builders on `pi.ui` (pure, non-privileged) stay unconditionally available; only the privileged `ctx.ui.*` dialog round-trips are gated by `ui`.

### 17.5 Write-gate enforcement point (closes § 15.2)

Enforce in the **layer-2 dispatch path**, not an `OpfsDriver` wrapper. The `OpfsDriver` instance is shared by layer 1 (pi's internal *session* sync writes, which must stay ungated) and layer 2 (the agent's file tools). A driver-level wrapper cannot distinguish the calling layer, so it would either gate layer-1 session writes (wrong) or need per-caller state. Approval is inherently a layer-2 (agent-tool) concern, so the per-mount `requiresApproval` check lives where layer-2 resolves the mount and dispatches to the JS driver — reached via the worker-side `withApproval` helper against the Rust `ApprovalStore`.

### 17.6 Hash pinning mechanics (closes § 15.3)

- **Algorithm:** SHA-256 (already used by `system-approvals.ts`; Web Crypto).
- **Computed:** over the **exact bytes written** at approval time (phase 2's write-approval records `(sha256, capabilities)`); recomputed at load time by `OPFSResourceLoader` and compared byte-for-byte.
- **Mismatch surfacing:** loud and per-extension — a hash-mismatch or missing-pin **skips that one bundle** and surfaces a visible error naming the extension and reason (tampered/unapproved). Never silent, never fails the whole reload.

### 17.7 `/reload` mid-session safety (closes § 15.4)

`/reload` **guards against an active turn**: if a turn is in flight it does not re-bind; it returns a "busy — try again when idle" message. Re-bind (re-run `loadExtensionsAsync` + renderer re-bind) happens only while the session is idle, which is already the safe path the per-session-rebuild flow uses.

---

## 18. Integration notes: PR #67 (OPFS handle-priming separation)

PR #67 (merged to main after Phase 1) changed the OPFS priming model. Phase 1 was rebased onto it (clean rebase; the only fixup was adding the now-required `MountPolicy.policy` field to #67's new test fixtures). The new model **must** be respected by Phases 2–4:

**The new contract.** The boot walk (`initOPFSStub` → `populateShadow`) no longer pre-opens sync handles — it only populates the shadow tree. Every synchronous OPFS read of a file that may have been written in a **previous** session must be preceded by an explicit `await primeSyncHandle(pathParts(absPath))`, or the read throws `"OPFS handle not primed"` and emits the `OPFS_NOT_PRIMED_MARKER` canary (`src/agent/fs-drivers/opfs.ts`). **Android and E2E tests assert that canary is absent across a normal boot/resume cycle** — any new un-primed read is caught even when a caller swallows the throw. `pathParts` is now exported from `src/stubs/opfs-paths.ts` (do not re-add local copies).

**Phase 1 alignment (already correct).** `AsyncOpfsDriver` (the layer-2 face of an OPFS mount) already primes on-demand before every read/write, so the write-gate path never trips the canary. #67 *validates* that design rather than breaking it.

**Phase 2 (Rust-owned pinned ledger + hash pinning) — adjustments:**
- `OPFSResourceLoader.loadExtensionsAsync` now calls `await primeSyncHandle(pathParts(extensionPath))` **before** `readFileSync(extensionPath)` in the user-bundle branch (and `primeResourceHandles()` for skills/prompts/themes/AGENTS.md). Phase 2's SHA-256 verification should be inserted **right after that already-primed read** — hash the `source` string that was just read; **no additional priming is required**, and no second read of the bundle should be introduced (a separate verify pass would need its own prime).
- Moving the approval ledger out of OPFS into Rust (§ 8) **removes** the JS-side OPFS read of `.approvals.json`, eliminating one priming concern rather than adding one.
- Use the exported `pathParts`; do not reintroduce a local helper.

**Phase 4 (`/reload`) — adjustments:**
- `/reload` re-runs `loadExtensionsAsync`, which now primes both the resource tree (`primeResourceHandles()`) and each bundle handle itself. `/reload` therefore needs **no extra priming logic** — the loader handles prior-session files. A bundle just written this session via the layer-2 write-gate is already primed by `AsyncOpfsDriver.writeFile`, and the loader's re-prime is idempotent.

**Phase 3 (capabilities) — minor:** #67 added a test-seam-gated built-in extension (`test-image-tool`, active only under `PIDROID_TEST_SEAM=1`). Built-in factories are trusted and carry no capability manifest, so the manifest/`wrapPiForExtension` capability work is unaffected; just ensure the empty-manifest default path does not misclassify built-ins.

---

## 19. Implementation status (2026-07-23)

**Delivered:** §11 `/reload` (the activation step of the install flow) and §17.1 phase 4's capabilities-on-the-approval-sheet, following upstream's own reload path — the worker calls `AgentSession.reload({ beforeSessionStart })` verbatim (the same call `handleReloadCommand` makes), guarded on the mid-turn safety rule from §17.5/§17.7, with per-extension load refusals re-emitted rather than swallowed. `OPFSResourceLoader.reload()` (previously a no-op) now re-reads through the same Phase 2 pin check and Phase 3 capability scoping as any other load — no new enforcement path was added for reload. The write-approval sheet now displays a bundle's declared capabilities (parsed pre-approval) as UX transparency; no Rust change accompanies this, since the pin already records capabilities and the loader already enforces them (§ 8, § 17.4).

**Deferred to Phase 4b:** §9 provenance labeling (agent-authored vs. user-authored extension content on the approval sheet). Not started in this phase.
