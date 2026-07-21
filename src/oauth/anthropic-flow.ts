/**
 * Anthropic (Claude Pro/Max) OAuth flow.
 *
 * Unlike `google.ts` (system-browser + deep-link callback captured directly
 * by `callback-handler.ts`), this flow runs *inside the worker* and is
 * registered with pi-coding-agent's `ModelRuntime.registerProvider("anthropic",
 * { oauth })`, which composes it onto the built-in Anthropic provider
 * (`composeModelProvider`) and adapts it to the native `AuthInteraction`
 * surface via its internal `adaptOAuth`. That means this module speaks the
 * legacy `ExtensionOAuthConfig` shape (`login`/`refreshToken`/`getApiKey`,
 * driven by `OAuthLoginCallbacks`) rather than the native `OAuthAuth`
 * (`login`/`refresh`/`toAuth`, driven by `AuthInteraction`) — see
 * `docs/superpowers/plans/2026-07-21-anthropic-oauth.md`'s "## CORRECTION"
 * section for why: `registerBundledOAuthFlowLoaders` (the mechanism this
 * module originally targeted) is a private, module-global, Node-only API
 * mutated on the wrong of pi-ai's two on-disk copies.
 *
 * `registerProvider` itself is called at worker init (a separate task); this
 * module only builds the `ExtensionOAuthConfig` object.
 *
 * Token HTTP (the actual exchange/refresh POST to Anthropic's token
 * endpoint) is deliberately NOT done here — Tauri's CSP blocks direct
 * fetch/XHR from the renderer/worker, so it must go through the Rust
 * `oauth_token_exchange`/`oauth_token_refresh` commands (see
 * `callback-handler.ts` for the equivalent Google-flow call site). That HTTP
 * plumbing is injected as `exchange`/`refresh` so this module stays testable
 * without Tauri, and so the worker-init task (which wires the real
 * Rust-routed functions) doesn't need to touch this file.
 */

import type { OAuthCredentials, OAuthLoginCallbacks } from "@earendil-works/pi-ai";
import { generateStateToken } from "./pkce";

// ── ExtensionOAuthConfig (legacy shape, defined locally) ─────────────────────
//
// `ModelRuntime.registerProvider`'s `oauth` option expects pi-coding-agent's
// `ExtensionOAuthConfig` (from `core/provider-composer.ts`), which its
// internal `adaptOAuth` translates into the native `OAuthAuth`/
// `AuthInteraction` surface. That type is NOT part of any public export
// surface we're allowed to import from:
//   - pi-ai's type-only compat subpath publishes it, but importing that
//     subpath is banned on this branch (see `tests/no-pi-ai-compat-import.test.ts`).
//   - `@earendil-works/pi-coding-agent`'s package.json `exports` map only
//     publishes `.` and `./rpc-entry` — `core/provider-composer.ts` (where
//     `ExtensionOAuthConfig` actually lives) isn't reachable through either.
// `registerProvider` accepts it structurally (no `instanceof` check), so a
// locally-declared interface with the same method shapes is sufficient —
// confirmed against `node_modules/@earendil-works/pi-coding-agent/dist/core/provider-composer.d.ts`
// at `@earendil-works/pi-coding-agent` 0.80.10 (pinned; re-verify if bumped).
// `OAuthCredentials`/`OAuthLoginCallbacks`, by contrast, ARE re-exported from
// `@earendil-works/pi-ai`'s public root (`dist/index.d.ts`: `export *  from
// "./auth/types.ts"` covers `OAuthCredentials`; `OAuthLoginCallbacks` is
// re-exported by name from the same barrel) — imported directly rather than
// redeclared, per AGENTS.md's type-composition-with-upstream convention.

/**
 * Legacy extension OAuth provider config, as consumed by
 * `ModelRuntime.registerProvider(id, { oauth })`. Structurally identical to
 * pi-coding-agent's internal `ExtensionOAuthConfig` (see module doc comment
 * above for why it's redeclared here instead of imported).
 */
export interface ExtensionOAuthConfig {
  /** Display name, e.g. "Claude". */
  name: string;
  login(callbacks: OAuthLoginCallbacks): Promise<OAuthCredentials>;
  refreshToken(credentials: OAuthCredentials): Promise<OAuthCredentials>;
  /** Side-effect-free: derives the bearer/API-key token from a valid credential. */
  getApiKey(credentials: OAuthCredentials): string;
}

// ── Anthropic OAuth constants ────────────────────────────────────────────────
//
// MIRRORED (not imported) from pi-coding-agent's private Anthropic OAuth
// module. `@earendil-works/pi-ai`'s package.json `exports` map only publishes
// `.` (dist/index.js) and `./compat` (type-only) — `dist/auth/oauth/anthropic.js`
// is not part of the public API surface. It's also unreachable even by a deep
// import: that module uses Node's `http.createServer` for its local callback
// server, which is Node-only and would break the worker bundle (Node-only
// deps are stubbed out via `vite.config.ts` aliases in `src/stubs/` — see
// AGENTS.md). So the constants below are copied verbatim rather than
// imported.
//
// Source: node_modules/@earendil-works/pi-ai/dist/auth/oauth/anthropic.js
// (also vendored, byte-identical, under
// node_modules/@earendil-works/pi-coding-agent/node_modules/@earendil-works/pi-ai/)
// at @earendil-works/pi-ai 0.80.10 (pinned version — see package.json).
// Re-verify these values against that file if pi-ai is ever bumped.

/** `client_id` for PiDroid/pi's shared Anthropic OAuth app (base64-decoded in pi's source too). */
export const ANTHROPIC_CLIENT_ID = atob("OWQxYzI1MGEtZTYxYi00NGQ5LTg4ZWQtNTk0NGQxOTYyZjVl");

/** Anthropic's authorization endpoint (opened in the system browser). */
export const ANTHROPIC_AUTHORIZE_URL = "https://claude.ai/oauth/authorize";

/**
 * Anthropic's token endpoint. Already present in Rust's
 * `ALLOWED_TOKEN_ENDPOINTS` (see `src-tauri/src/oauth_window.rs`, Task 1).
 * Exported so Task 4's Rust-routed `exchange`/`refresh` implementations (and
 * a future `registry.ts` entry, if one is added) can reuse this single
 * source of truth instead of re-copying the literal.
 */
export const ANTHROPIC_TOKEN_URL = "https://platform.claude.com/v1/oauth/token";

/** Space-joined OAuth scopes requested at authorization time. */
export const ANTHROPIC_SCOPES =
  "org:create_api_key user:profile user:inference user:sessions:claude_code user:mcp_servers user:file_upload";

/** PiDroid's registered native-app redirect URI (RFC 8252 §7.1 private-use scheme). */
export const ANTHROPIC_REDIRECT_URI = "pidroid://oauth-callback";

// ── Injected deps ────────────────────────────────────────────────────────────

/** Result of a successful authorization-code exchange. */
export interface AnthropicExchangeResult {
  access: string;
  refresh: string;
  expires: number;
}

/** Result of a successful refresh-token exchange. `refresh` is absent when the IdP doesn't rotate it. */
export interface AnthropicRefreshResult {
  access: string;
  refresh?: string;
  expires: number;
}

export interface CreateAnthropicOAuthConfigDeps {
  /**
   * Exchange an authorization code for tokens. Routed through Rust
   * (`oauth_token_exchange`) by the real implementation — Tauri's CSP blocks
   * direct fetch from the worker/renderer. Injected so tests can fake it.
   */
  exchange(params: {
    code: string;
    state: string;
    verifier: string;
    redirectUri: string;
  }): Promise<AnthropicExchangeResult>;
  /**
   * Exchange a refresh token for a new access token. Routed through Rust
   * (`oauth_token_refresh` or equivalent) by the real implementation.
   * Injected so tests can fake it.
   */
  refresh(params: { refreshToken: string }): Promise<AnthropicRefreshResult>;
  /** PKCE verifier/challenge pair generator. Reuses `src/oauth/pkce.ts` in production. */
  pkce(): Promise<{ verifier: string; challenge: string }>;
}

// ── Manual-code / redirect-URL parsing ───────────────────────────────────────

interface ParsedAuthorizationInput {
  code?: string;
  state?: string;
}

/**
 * Parse what the `manual_code` prompt resolves with: the full
 * `pidroid://oauth-callback?code=...&state=...` redirect URL, in production
 * always the one auto-captured by `App.tsx`'s deep-link handler (see
 * `src/lib/oauth-interaction-bridge.ts`) — there is no bare-code manual-paste
 * UI in PiDroid's "Sign in with Claude" flow today. Mirrors the shape of pi's
 * own `parseAuthorizationInput` (same source file as the constants above),
 * minus the CLI-only `code#state` shorthand, which isn't relevant to
 * PiDroid's UI — including its bare-code fallback branch, kept for parity
 * with pi's parser. Note that `login()` below now requires `state` to be
 * present and matching (CSRF hardening), so a bare code parsed by the
 * fallback branch can never actually complete a login even though this
 * function still recognizes it structurally.
 */
function parseAuthorizationInput(input: string): ParsedAuthorizationInput {
  const value = input.trim();
  if (!value) return {};

  try {
    const url = new URL(value);
    return {
      code: url.searchParams.get("code") ?? undefined,
      state: url.searchParams.get("state") ?? undefined,
    };
  } catch {
    // Not a URL — fall through to the other formats.
  }

  if (value.includes("code=")) {
    const params = new URLSearchParams(value);
    return {
      code: params.get("code") ?? undefined,
      state: params.get("state") ?? undefined,
    };
  }

  return { code: value };
}

// ── The flow ──────────────────────────────────────────────────────────────────

/**
 * Build the Anthropic `ExtensionOAuthConfig` for `ModelRuntime.registerProvider`.
 * `deps` supplies the Rust-routed token HTTP (`exchange`/`refresh`) and the
 * PKCE generator, so this module has no direct Tauri/`fetch`/Web-Crypto
 * dependency and is fully unit-testable.
 *
 * The PKCE/authorize-URL/state/exchange logic is unchanged from the flow's
 * original `OAuthAuth` shape — only the callback surface (`OAuthLoginCallbacks`
 * instead of `AuthInteraction`) and the returned credential shape
 * (`OAuthCredentials`, no `type` tag — the runtime adds `type:"oauth"` itself)
 * changed.
 */
export function createAnthropicOAuthConfig(deps: CreateAnthropicOAuthConfigDeps): ExtensionOAuthConfig {
  return {
    name: "Claude",

    async login(callbacks: OAuthLoginCallbacks): Promise<OAuthCredentials> {
      const { verifier, challenge } = await deps.pkce();
      // Fresh, independent random state (not derived from the PKCE verifier).
      // Pi's own CLI implementation reuses `state: verifier` — a quirk of its
      // local-callback-server design, where the server itself binds the
      // expected state to the verifier it already holds. PiDroid instead
      // follows standard OAuth CSRF practice (an independent, unguessable
      // state token per login attempt), matching PiDroid's own Google flow
      // (`callback-handler.ts`). Anthropic's authorize/token endpoints only
      // ever see the SHA-256 `code_challenge`, never the verifier itself, so
      // there's no cross-check on our end that requires state and verifier
      // to differ — this is a defense-in-depth choice, not a workaround for
      // a documented Anthropic-side rejection.
      const state = generateStateToken();

      const authorizeParams = new URLSearchParams({
        code: "true",
        client_id: ANTHROPIC_CLIENT_ID,
        response_type: "code",
        redirect_uri: ANTHROPIC_REDIRECT_URI,
        scope: ANTHROPIC_SCOPES,
        code_challenge: challenge,
        code_challenge_method: "S256",
        state,
      });
      const url = `${ANTHROPIC_AUTHORIZE_URL}?${authorizeParams.toString()}`;

      callbacks.onAuth({
        url,
        instructions:
          "Complete login in your browser. If the browser is on another device, paste the final redirect URL here.",
      });

      if (!callbacks.onManualCodeInput) {
        throw new Error("Anthropic OAuth: this login UI does not support manual code input.");
      }
      const input = await callbacks.onManualCodeInput();

      const parsed = parseAuthorizationInput(input);
      if (!parsed.code) {
        throw new Error("Anthropic OAuth: no authorization code found in the pasted input.");
      }
      // `state` is mandatory, not skip-when-absent: in production, `onManualCodeInput` is
      // ALWAYS resolved with the full captured `pidroid://oauth-callback?code=...&state=...`
      // deep-link URL (see `src/lib/oauth-interaction-bridge.ts` / `App.tsx`'s deep-link
      // handler) — there is no bare-code manual-paste UI in PiDroid's "Sign in with Claude"
      // flow. A callback with no `state` (or a mismatched one) is therefore never legitimate
      // and must be rejected identically — previously this compared `parsed.state !== state`
      // ONLY when `parsed.state !== undefined`, which let a `pidroid://oauth-callback?code=...`
      // redirect with `state` stripped out entirely bypass the CSRF check.
      if (parsed.state !== state) {
        throw new Error("Anthropic OAuth: state mismatch — possible CSRF, aborting login.");
      }

      const tokens = await deps.exchange({
        code: parsed.code,
        state,
        verifier,
        redirectUri: ANTHROPIC_REDIRECT_URI,
      });
      return { access: tokens.access, refresh: tokens.refresh, expires: tokens.expires };
    },

    async refreshToken(credentials: OAuthCredentials): Promise<OAuthCredentials> {
      const t = await deps.refresh({ refreshToken: credentials.refresh });
      return { access: t.access, refresh: t.refresh ?? credentials.refresh, expires: t.expires };
    },

    getApiKey(credentials: OAuthCredentials): string {
      return credentials.access;
    },
  };
}
