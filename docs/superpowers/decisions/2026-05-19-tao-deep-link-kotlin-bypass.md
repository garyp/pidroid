# Decision: Bypass tao#1217 deep-link NullPtr panic via Kotlin MainActivity override

**Status:** Active workaround (2026-05-19)
**Commit:** `57b1b10`
**Related:** `src-tauri/android/app/src/main/java/app/pidroid/MainActivity.kt`

## Context

PiDroid uses `tauri-plugin-deep-link` to receive `pidroid://` intents (prerequisite for OAuth in Phase 6). When any `android.intent.action.VIEW` intent arrives — whether on cold-start via `onActivityCreate` or hot-delivery via `onNewIntent` — tao 0.35.2 panics with `NullPtr("get_object_class")` in `ndk_glue.rs`. The bug is tracked upstream at [tauri-apps/tao#1217](https://github.com/tauri-apps/tao/issues/1217) and is unfixed in all released tao versions as of 2026-05-19.

## Alternatives considered

1. **Upgrade tao** — no released version contains a fix; the issue is open. Would require patching Cargo to point at an unreleased git SHA, which adds a different kind of fragility.

2. **Add a Cargo `[patch]` against tao's git main** — main is not guaranteed stable; we'd be tracking an unversioned upstream. Risky for a production path.

3. **Kotlin `MainActivity` intercept (chosen)** — override `onCreate` to neutralise any `VIEW` intent before calling `super` (so tao's `handle_intent` sees a plain `MAIN` intent), and override `onNewIntent` to intercept VIEW intents before they reach `WryActivity`'s Rust handler. Deliver the URI to the WebView via `evaluateJavascript` as a `pidroid-deep-link` CustomEvent. A `__deepLinkBridge` `JavascriptInterface` provides a `notifyReady()` for cold-start replay after the JS listener is registered.

## Decision

Use the Kotlin MainActivity intercept. The workaround is entirely in `src-tauri/android/app/src/main/java/app/pidroid/MainActivity.kt` and `src/lib/deep-link.ts`, is self-contained, and does not touch tao or Tauri internals.

`deep-link.ts` installs a CustomEvent listener alongside the normal `tauri-plugin-deep-link` subscription path, which is guarded by `#[cfg(not(android))]` in `src-tauri/src/deep_link.rs` so the normal Tauri path stays active on desktop.

## Consequences

**Positive:**
- All three deep-link emulator spec tests pass.
- No dependency on an unreleased tao version.
- The intercept is isolated to one Kotlin file and one TS file; it adds no Rust complexity.

**Negative:**
- Two code paths for deep-link delivery: Tauri event (desktop) and CustomEvent (Android). `deep-link.ts` abstracts this but the split exists.
- The Kotlin override must be kept in sync if `MainActivity` is significantly refactored.

## Reversibility

When tao#1217 is fixed and PiDroid upgrades to a tao release that contains the fix:
1. Remove the `VIEW` intent interception from `MainActivity.kt` (keep the class if other overrides are still needed).
2. Remove the CustomEvent listener and `notifyDeepLinkReady()` from `deep-link.ts`.
3. Re-enable `on_open_url` and `get_current` in `src-tauri/src/deep_link.rs` (remove `#[cfg(not(android))]` guards).
4. Re-run the deep-link Android spec to confirm.

The workaround should be removed as soon as tao ships a fix — leaving it in place post-fix adds dead code and split paths for no benefit.
