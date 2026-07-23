# Decision: the QuickJS `javascript` tool gets the agent's layer-2 file access

**Status:** Accepted (2026-07-23)
**Supersedes (in part):** `docs/superpowers/specs/2026-07-21-extension-authoring-security-design.md` §3, §10.2–10.3, which framed the QuickJS tool as OPFS-excluded (layer-3, "zero ambient OPFS") for v1.

## Context

The QuickJS `javascript` tool (`src/agent/js-engine/`) lets the agent run arbitrary JS with an injected `fs.*` capability. Historically its `fs.*` went straight to the raw Rust `fs_bridge` commands (`src/agent/js-engine/host-api.ts` took a raw `invoke`), which structurally could serve only the Rust-backed mounts (sandbox, bundled docs) — every OPFS (`js:`) mount returned "path under JS-only mount". So the js tool could reach strictly *less* of the filesystem than the agent's own read/write/ls tools, which reach OPFS mounts per the per-mount layer-2 policy (e.g. `resources`, `settings` are `layer2_read`/`layer2_write`).

That asymmetry is an inconsistency with no benefit *for the tool*: the js tool runs **agent-directed** code at the **same trust level** as the agent's other tools. Anything the agent can do with `read`/`write`/`edit` it should be able to do via the `javascript` tool, and nothing more.

## Why the old posture existed, and why it doesn't block this

The security design's "zero ambient OPFS" argument (§10.2–10.3) is aimed at a **future** use case: running *untrusted extensions* inside the QuickJS sandbox (v2), where the guest may be malicious/tainted. That property is about the **engine**: the guest gets *only* what the host injects. It is independent of *what* the host injects. Injecting the agent's full layer-2 fs for the **tool** does not weaken the isolation primitive — a future extension-in-QuickJS context can inject a *narrower* fs (or none). So the tool and the eventual extension-sandbox can coexist with different injected capabilities.

## Decision

Back the js tool's `fs.*` with the **layer-2 `LayerDispatcher`** (the same object the agent's `ExecutionEnvAdapter` uses), instead of a raw `invoke`. `createFsHostApi` now takes a `HostFsBackend` (satisfied by `LayerDispatcher`); `worker.ts` passes `layer2Dispatcher`.

Consequences:

- The js tool reaches OPFS mounts exactly per the **per-mount layer-2 policy**: it can read `settings`/`models`/`resources`, write `resources`/`settings` (behind the same write-approval sheet the agent gets), and — like the agent — **cannot** read `agent/sessions` or the approval ledger (`layer2_read: false`).
- The **layer-3 concept is retired.** There is one agent-facing access level (layer 2), one dispatcher, one policy. `LayerDispatchPolicy` / `layer2V1()` / `layer3V1()` (the old driver-kind allowlists) are removed.
- Binary reads/writes still round-trip byte-exact: the dispatcher owns the binary envelope + Android IPC wrapping, so `host-api.ts` no longer hand-rolls it.
- The Rust boundary still enforces per-mount `layer2_read`/`layer2_write` for the mounts it serves (defense in depth), so the js tool is validated the same way regardless of path.

## Alternatives considered

- **Keep the js tool OPFS-excluded (structural, at the Rust boundary).** Rejected: it's an inconsistency the agent works around by just using its own file tools, and "enforced by Rust erroring on `js:` mounts" is an accidental boundary, not a policy.
- **Add per-mount `layer3_read`/`layer3_write` fields and give the js tool its own stricter policy.** Rejected as premature: there is no mount today the agent may read but the js tool should not. If the extension-in-QuickJS work (v2) needs a narrower capability, it injects one at that call site — it does not need a parallel per-mount policy axis now (YAGNI).

## Scope

This is about the `javascript` **tool** (agent-invoked). It does not change the plan to use the QuickJS **engine** as the isolation primitive for untrusted extensions (v2); that work will inject whatever capability set is appropriate for extensions.
