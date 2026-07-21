/**
 * PKCE (Proof Key for Code Exchange) helpers for OAuth 2.0 Authorization Code flow.
 *
 * RFC 7636: https://datatracker.ietf.org/doc/html/rfc7636
 * RFC 8252: https://datatracker.ietf.org/doc/html/rfc8252 (native apps)
 *
 * All crypto uses Web Crypto API (SubtleCrypto), which is available in both
 * the main thread and Web Workers on modern WebViews.
 */

/** Minimum and maximum code_verifier lengths per RFC 7636 §4.1. */
const VERIFIER_MIN_LENGTH = 43;
const VERIFIER_MAX_LENGTH = 128;

/** Characters allowed in a code_verifier (UNRESERVED chars per RFC 3986). */
const VERIFIER_CHARSET = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";

/**
 * Generate a cryptographically random PKCE code_verifier.
 *
 * Returns a random string of `length` characters from the unreserved set
 * defined in RFC 7636 §4.1. The default length (96) is well within the
 * 43–128 range required by the spec.
 */
export function generateCodeVerifier(length: number = 96): string {
  if (length < VERIFIER_MIN_LENGTH || length > VERIFIER_MAX_LENGTH) {
    throw new Error(
      `code_verifier length must be between ${VERIFIER_MIN_LENGTH} and ${VERIFIER_MAX_LENGTH}, got ${length}`,
    );
  }
  const bytes = crypto.getRandomValues(new Uint8Array(length));
  return Array.from(bytes)
    .map((b) => VERIFIER_CHARSET[b % VERIFIER_CHARSET.length])
    .join("");
}

/**
 * Compute the PKCE code_challenge from a code_verifier.
 *
 * code_challenge = BASE64URL(SHA-256(ASCII(code_verifier)))  — RFC 7636 §4.2
 *
 * Uses SubtleCrypto (Web Crypto) for the SHA-256 hash — no external deps.
 */
export async function computeCodeChallenge(verifier: string): Promise<string> {
  const encoded = new TextEncoder().encode(verifier);
  const digest = await crypto.subtle.digest("SHA-256", encoded);
  return base64UrlEncode(new Uint8Array(digest));
}

/**
 * Generate a cryptographically random state token for CSRF protection.
 *
 * The state token MUST NOT equal the code_verifier — some IdPs (notably
 * Anthropic) reject requests where state === verifier as a security measure.
 * This function always generates a fresh, independent token.
 */
export function generateStateToken(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(32));
  return base64UrlEncode(bytes);
}

/**
 * Generate a PKCE verifier/challenge pair in one call.
 *
 * Thin combinator over `generateCodeVerifier`/`computeCodeChallenge` above,
 * matching the `pkce(): Promise<{verifier, challenge}>` shape that
 * `ExtensionOAuthConfig`'s injected deps expect — see
 * `CreateAnthropicOAuthConfigDeps` in `src/oauth/anthropic-flow.ts`, wired
 * to this function at worker init (`src/agent/worker.ts`).
 */
export async function generatePkcePair(): Promise<{ verifier: string; challenge: string }> {
  const verifier = generateCodeVerifier();
  const challenge = await computeCodeChallenge(verifier);
  return { verifier, challenge };
}

/**
 * Encode raw bytes as a BASE64URL string (no padding, URL-safe alphabet).
 * RFC 4648 §5.
 */
export function base64UrlEncode(bytes: Uint8Array): string {
  let binary = "";
  for (let i = 0; i < bytes.length; i++) {
    binary += String.fromCharCode(bytes[i]);
  }
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=/g, "");
}
