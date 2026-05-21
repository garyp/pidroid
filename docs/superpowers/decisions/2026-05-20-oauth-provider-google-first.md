# Decision: OAuth provider strategy — Google-first with generic registry

**Status:** Accepted (2026-05-20)
**Commits:** `3b85f0b` (Google OAuth implementation), `327fa6f` (generic provider registry)

## Context

Phase 6 Task 7 adds OAuth authentication. PiDroid's primary inference back-end has historically been the Anthropic API (Claude models). The obvious first OAuth provider would be Anthropic — users could sign in with their Anthropic account and access Claude directly.

## Why not Anthropic OAuth

In March 2026, Anthropic sent legal cease-and-desist notices to third-party applications that had integrated Anthropic OAuth and blocked workspace tokens for third-party apps. At the time of implementation (May 2026), Anthropic does not offer a publicly documented, stable OAuth flow for third-party mobile applications. Implementing an Anthropic OAuth path would mean building against an undocumented and legally contested integration.

## Why Google first

1. **Stable, documented OAuth flow.** Google Identity Platform has a well-specified OAuth 2.0 + PKCE flow (RFC 7636) with public documentation and SLAs.
2. **RFC 8252 support.** Private-use URI scheme callbacks (`pidroid://oauth-callback`) are explicitly supported by Google's authorization server, as required by the native-app OAuth best practice.
3. **Gemini API access.** Google OAuth user tokens are accepted by the Gemini API for inference. This means Google-authenticated users can use Gemini models without needing a separate API key.
4. **Long-term strategic fit.** Android is the primary PiDroid target platform. Google is the platform vendor. A Google sign-in integration is a natural fit for Android users.

## Generic provider registry

Rather than hard-coding Google throughout the OAuth stack, `327fa6f` introduces:
- `OAuthProviderConfig` interface and `OAUTH_PROVIDERS` registry (`src/oauth/registry.ts`)
- `google.ts` as a thin config wrapper (not a special-cased branch)
- `callback-handler.ts` is provider-agnostic: it scans in-flight state to identify the provider, no Google-specific branches
- `oauth_window.rs` has a generic `ALLOWED_TOKEN_ENDPOINTS` slice

Adding a second OAuth provider (e.g., GitHub, Microsoft) requires:
1. Adding a config entry to `OAUTH_PROVIDERS`
2. Adding its token endpoint to `ALLOWED_TOKEN_ENDPOINTS` in Rust
3. Wiring its sign-in button in `SettingsView.tsx`

No structural changes needed.

## Security boundary

The token endpoint allowlist is enforced in Rust (`src-tauri/src/oauth_window.rs`). JS cannot inject an arbitrary token endpoint — the allowlist rejects anything not in `ALLOWED_TOKEN_ENDPOINTS`. PKCE state is in-memory only (single-use, CSRF-checked on callback). Tokens are stored in Stronghold (the same vault as API keys).

## Consequences

**Positive:**
- Working OAuth with a stable, legally clear provider on day one.
- Generic registry means adding a second provider is a small, bounded change.
- Google sign-in is familiar to Android users.

**Negative:**
- Users who only have Anthropic accounts need to either use an API key or wait for a future Anthropic OAuth integration.
- The Google OAuth client ID is bundled in the app — this is standard practice for native apps (RFC 8252) but means it's visible in the APK. The server-side PKCE code verifier prevents misuse by other apps with the same client ID.

## Reversibility

The generic registry makes provider order non-structural. Adding Anthropic OAuth in the future (if they offer a stable third-party flow) is a config + endpoint addition.
