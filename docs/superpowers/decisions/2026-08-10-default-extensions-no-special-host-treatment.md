# Decision: Default extensions get no special host treatment beyond being bundled

**Status:** Accepted (2026-08-10)
**See also:** PR #107 (decouple two default extensions); `src/agent/worker.ts` (extension registration list); `src/agent/extension-host.ts` / `src/agent/extension-capabilities.ts` (capability enforcement); AGENTS.md — "Architecture" orientation.

## Principle

A PiDroid **default (built-in) extension** — anything under `src/extensions-default/` that the app registers automatically at worker boot — must depend on **nothing that a regular third-party extension could not also obtain** through the public extension API + declared capabilities. The *only* thing that makes a default extension "default" is that it ships with the app and is enabled by default. The runtime's only special handling of it should be **instantiating its factory**.

Corollary: anything a default extension needs but a third-party extension cannot get is, by definition, host special-treatment — and therefore a signal that the **public extension API has a gap**.

## Why

Default extensions are our own dogfood of the extension platform. If they quietly rely on privileged host wiring, then:
- the extension API's real capabilities are untested by the extensions users see working, and
- we can't honestly tell third-party authors "you can build what our built-ins build."

Keeping built-ins on the public API keeps the platform honest and the built-ins portable.

## Two forms of coupling (worst → acceptable → ideal)

1. **Runtime reaches into the extension** (worst). The runtime imports an extension's functions/constants and drives them itself. Example (removed in PR #107): `gate-tool-def.ts` imported `permissionGate`/`GATED_TOOLS` and wrapped tool definitions; `pi-rpc-server.ts` imported `setLocalLlm*` module setters. This is a hard encapsulation violation and must not be reintroduced.

2. **Explicit dependency injection of a host capability** (acceptable stop-gap). The runtime hands the extension factory a host-provided function/object at construction — the same pattern used for `web-fetch`←`netFetch`(historical), `anthropic-oauth`←`exchange/refresh/pkce`, `local-model-provider`←`invoke`/`LocalModelControl`, `permission-gate`←`gateConfirm`. Cleaner than (1) and honestly labeled, but **still special treatment**: a third-party extension cannot ask the host for these. Treat every injected dep as a **TODO marker for a missing public capability**, not a permanent design.

3. **Public extension API + declared capability** (ideal). The extension uses only `ExtensionAPI`/`ctx` surfaces (`pi.on`, `pi.registerTool`, `pi.registerProvider`, `pi.fetch`, `ctx.ui`, …) gated by declared capabilities. A third-party extension could do the identical thing. This is the target state for every default extension.

## Current state (as of PR #107)

**Already at the ideal (reference shape):**
- `mobile-defaults`, `undo-redo`, `todo`, `cache-miss-notices` — no injected deps.
- `web-fetch` — uses the public `network` capability (`pi.fetch`), no injection.

**Still on stop-gap DI — each maps to a specific missing public API:**
- `permission-gate` ← `gateConfirm`. Gap: a **rich confirmation UI** (structured layout + scroll/collapse of arbitrary LLM-authored code). Closest to closable: improve `ctx.ui.select`/`SelectSheet` (e.g. markdown title with a capped-scroll code block) or use `ctx.ui.custom` (A2UI), then the gate uses the public `ui` capability with no injection. See PR #107's discussion of `SelectSheet.tsx` vs `ApprovalSheet.tsx`. **Caveat:** the permission gate is *also* a security control, and there is an open question about whether it should be a default extension at all vs. built into core — which, if resolved toward "core," changes this line's calculus. See [`docs/superpowers/plans/2026-08-10-permission-gate-security-and-core-vs-extension.md`](../plans/2026-08-10-permission-gate-security-and-core-vs-extension.md).
- `anthropic-oauth` ← `exchange`/`refresh`/`pkce`. Gap: **OAuth support** in the provider/extension API (pi has an `oauth` provider-config path worth investigating).
- `local-model-provider` ← `invoke` + `LocalModelControl`. Two gaps: (a) **native-plugin access** (raw Tauri `invoke` is genuinely privileged — should become a sanctioned capability, not raw invoke); (b) **host-invokable commands** the main-thread UI drives (`set_local_llm_*`, `load_local_model`), which wants a general "extension registers its own RPC/host-invokable commands" mechanism. Hardest and biggest.

## How to apply

- When adding or modifying a default extension, prefer the public API + a declared capability. Reach for DI only when the needed capability does not exist yet — and when you do, leave a `TODO` at the injection site pointing here.
- Never reintroduce form (1): the runtime must not import from `src/extensions-default/*` anything other than the extension factory it registers. (`pi-rpc-server.ts` importing a *contract* the extension implements — e.g. `LocalModelControl` from `src/agent/local-model-control.ts` — is dependency inversion, not a reach-in, and is acceptable.)
- Each stop-gap is a candidate work item: closing it means designing the missing public extension API so the built-in (and any third-party extension) can use it without host wiring.
