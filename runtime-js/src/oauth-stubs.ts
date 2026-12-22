// Stub OAuth flows (plan 2h Task 8, spec C19). The runtime never holds a sign-in's tokens: Rust signs in, refreshes and
// substitutes the real token at egress, so the JS side sees only the placeholder. pi-ai still wants an OAuth flow for a
// provider whose credential is `oauth` (`lazyOAuth` loads it on the first `toAuth`, pi-ai 1.8.0 `dist/auth/helpers.js`
// L37–51), and normally loads the real one through a dynamic import of Node-only modules (`node:http`, `node:crypto`;
// `dist/auth/oauth/load.js`). Upstream's bundle hook `registerBundledOAuthFlowLoaders` (`load.js`, as `dist/bun-oauth.js`
// uses it for a standalone Bun binary) replaces that import, so these stubs are all the bundle holds. It is not in
// pi-ai's package exports, hence the file-path import (plan Decision 9). `ProviderSet` reports every `oauth`
// credential with `expires: Number.MAX_SAFE_INTEGER`, so `resolveStoredOAuth` (`dist/auth/resolve.js` L96–105) never
// refreshes: the stubs' `login` and `refresh` are unreachable in a working runtime and throw if something does.
import { registerBundledOAuthFlowLoaders } from "../node_modules/@earendil-works/pi-ai/dist/auth/oauth/load.js";

/** Why a sign-in or refresh attempted in JS fails. */
export const SIGN_IN_ELSEWHERE = "sign-in and refresh run in Settings → Providers";

type StubFlow = {
  name: string;
  login: (...args: unknown[]) => Promise<never>;
  refresh: (...args: unknown[]) => Promise<never>;
  toAuth: (credential: { access: string }) => Promise<{ apiKey: string }>;
};

/** `openai` is the one provider with a flow PiDroid uses (Sign in with ChatGPT); the placeholder is the bearer. */
const openaiChatGPT: StubFlow = {
  name: "OpenAI (ChatGPT subscription)",
  login: async () => {
    throw new Error(SIGN_IN_ELSEWHERE);
  },
  refresh: async () => {
    throw new Error(SIGN_IN_ELSEWHERE);
  },
  toAuth: async c => ({ apiKey: c.access }),
};

/** A flow PiDroid has no sign-in for: every method throws. */
function unused(key: string): StubFlow {
  const fail = async (): Promise<never> => {
    throw new Error(`no sign-in flow ${key} in PiDroid`);
  };
  return { name: key, login: fail, refresh: fail, toAuth: fail };
}

/** Registers the loader keys of `dist/bun-oauth.js`, once per runtime boot. */
export function installOAuthStubs(): void {
  registerBundledOAuthFlowLoaders({
    anthropic: async () => unused("anthropic"),
    openaiCodex: async () => unused("openaiCodex"),
    openaiChatGPT: async () => openaiChatGPT,
    githubCopilot: async () => unused("githubCopilot"),
    openrouter: async () => unused("openrouter"),
    kimiCoding: async () => unused("kimiCoding"),
    meta: async () => unused("meta"),
    xai: async () => unused("xai"),
    radius: async () => unused("radius"),
    googleAiUltra: async () => unused("googleAiUltra"),
  });
}
