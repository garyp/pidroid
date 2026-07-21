/**
 * anthropic-oauth-provider — registers PiDroid's Anthropic (Claude Pro/Max)
 * OAuth flow via pi-coding-agent's DOCUMENTED provider-registration path.
 *
 * Per `node_modules/@earendil-works/pi-coding-agent/docs/custom-provider.md`
 * ("Registering Providers" / "OAuth Support"), the sanctioned way to add or
 * augment a provider is an extension factory calling
 * `pi.registerProvider(providerId, config)` — not a direct
 * `ModelRuntime.registerProvider(...)` call from worker init code. Both
 * bottom out in the same `ModelRuntime.registerProvider` (see
 * `src/agent/extension-host.ts`'s `wrapPiForExtension`, which copies
 * `registerProvider` through unmodified), so this is a no-behavior-change
 * move onto the documented, dual-pi-ai-copy-safe route.
 *
 * `models`/`api`/`streamSimple`/`baseUrl`/`apiKey` are deliberately omitted
 * so the built-in Anthropic catalog + Messages-API impl (with its
 * `sk-ant-oat` Bearer sniff) are inherited via `composeModelProvider`'s
 * `base` — see the doc's "Override Existing Provider" section ("When only
 * `baseUrl` and/or `headers` are provided (no `models`), all existing
 * models for that provider are preserved with the new endpoint" — the same
 * preservation applies when only `oauth` is provided).
 *
 * Mirrors the closed-over-deps factory shape used by `web-fetch.ts`
 * (`webFetchFactory(deps) => (pi: ExtensionAPI) => void`).
 */
import type { ExtensionAPI, ExtensionFactory } from "@earendil-works/pi-coding-agent";
import { createAnthropicOAuthConfig, type CreateAnthropicOAuthConfigDeps } from "../oauth/anthropic-flow";

export type AnthropicOAuthProviderDeps = CreateAnthropicOAuthConfigDeps;

export function anthropicOAuthProviderFactory(deps: AnthropicOAuthProviderDeps): ExtensionFactory {
  return (pi: ExtensionAPI): void => {
    pi.registerProvider("anthropic", {
      oauth: createAnthropicOAuthConfig(deps),
    });
  };
}

export default anthropicOAuthProviderFactory;
