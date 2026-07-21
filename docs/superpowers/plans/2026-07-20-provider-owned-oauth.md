# Provider-Owned OAuth Migration Plan

**Date:** 2026-07-20
**Status:** Planned (design note — the effort to take up right after the Pi 0.80.10 migration)
**Scope:** Evaluate and (if worthwhile) migrate PiDroid's OAuth login onto Pi's new provider-owned auth (`Models.login` / `AuthInteraction`, 0.80.8), potentially retiring some custom OAuth plumbing. This is a design note to seed a proper brainstorming → spec → plan cycle; it is **not** an approved implementation plan yet. Depends on the Pi 0.80.10 migration being complete (it establishes `ModelRuntime` + the `CredentialStore`).

## 1. Motivation

0.80.8 made authentication **provider-owned**: OAuth flows (Anthropic, OpenAI Codex, GitHub Copilot, xAI, …) are exposed through canonical provider methods and driven by a provider-neutral interaction interface:

- `Models.login(providerId, type: AuthType, interaction: AuthInteraction): Promise<Credential>` and `Models.logout(providerId)`, mirrored on `ModelRuntime`.
- `AuthInteraction` — the renamed (`AuthLoginCallbacks` → `AuthInteraction`) login-interaction interface exposing `prompt()`/`notify()`, used by both API-key and OAuth flows. Device-code and selection callbacks are supplied by the caller.
- Legacy built-in OAuth provider objects, the global OAuth registry, and low-level login/refresh functions were **removed**; the `oauth` subpath retains only extension-compat types.
- Stored OAuth credentials live in the same `CredentialStore` PiDroid now owns (per the migration's `StrongholdCredentialStore`), with refresh handled under the store lock.

The opportunity: PiDroid currently carries its own OAuth flow (`docs/architecture/oauth-flow.md`, provider registry, Android custom-tabs handling). Some of that may collapse onto `ModelRuntime.login(...)` + a PiDroid `AuthInteraction` implementation, reducing bespoke code and keeping token refresh consistent with upstream.

## 2. What to investigate first

1. **Current PiDroid OAuth architecture** — read `docs/architecture/oauth-flow.md` and the OAuth code (provider registry, redirect/custom-tabs handling, token storage, `llm_set_active_provider`). Catalog exactly which pieces are PiDroid-specific (Android custom tabs, redirect capture, Stronghold) vs. generic OAuth mechanics.
2. **`AuthInteraction` fit** — can PiDroid implement `AuthInteraction.prompt()/notify()` such that the provider-driven flow reaches PiDroid's Android UI (custom tabs / device-code display / provider selection)? The interaction runs inside the **worker**, but the actual browser/custom-tab launch is a **main-thread/native** concern — map how `prompt()`/`notify()` calls cross the worker↔main boundary (likely via Pi RPC UI-request, like the existing approval flow).
3. **Where login runs** — `ModelRuntime` lives in the worker. `login()` is async and may block on user interaction; confirm this composes with PiDroid's RPC UI-request pattern and doesn't stall boot.
4. **Refresh** — upstream refreshes OAuth under the store lock. Confirm PiDroid's `StrongholdCredentialStore` `modify()` serialization satisfies that, and that refreshed tokens persist to Stronghold.
5. **Which providers** — scope to the providers PiDroid actually supports (Anthropic first, given the hardcoded active provider).

## 3. Candidate design (to validate, not final)

- Implement a `PiDroidAuthInteraction` that bridges `prompt()`/`notify()` to the main thread via Pi RPC UI-requests, which launch Android custom tabs / show device codes / present provider selection, and return the result to the worker.
- Replace PiDroid's bespoke OAuth orchestration with `modelRuntime.login(providerId, "oauth", piDroidAuthInteraction)`; store the returned `Credential` through the existing `StrongholdCredentialStore` (or let the runtime persist it, since it was built with that store).
- Keep PiDroid-specific native bits (custom-tabs launch, redirect capture) as the *implementation* of the interaction callbacks; delete the generic OAuth flow/registry that upstream now owns.
- `logout` → `modelRuntime.logout(providerId)` (deletes the stored credential).

## 4. Risks

- **Higher risk than the migration** — this touches the working Android OAuth path. Regressions block sign-in entirely. Must be gated behind thorough Android testing on real provider flows.
- **Worker↔native boundary** for interactive login is the crux; get the RPC UI-request bridging right or logins hang.
- Upstream removed the low-level OAuth functions — if PiDroid depended on any of them, there is no fallback but the new `login()` path.
- Provider coverage differences (device-code vs. redirect) across Anthropic/Copilot/xAI.

## 5. Test matrix (when this becomes a real spec)

- **Unit:** `PiDroidAuthInteraction` callback bridging; credential persistence/refresh through `StrongholdCredentialStore`.
- **Playwright:** the login UI flow with a mocked provider (device-code + redirect paths); logout clears the credential.
- **Android (mandatory):** a real end-to-end OAuth login for at least Anthropic on-device, refresh across a worker restart, and logout.
- **Journey:** log in → provider becomes authenticated → model available → survives worker restart → logout removes it.

## 6. Next step

Run a focused brainstorming pass starting from investigation item #1, then write a full spec. Do **not** start implementation until the Pi 0.80.10 migration is merged and green (this depends on `ModelRuntime` + `StrongholdCredentialStore`).
