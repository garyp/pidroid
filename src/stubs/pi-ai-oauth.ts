// Stub for @earendil-works/pi-ai/oauth.
//
// PiDroid does not use OAuth flows in Phase 4a (users supply API keys via
// the Settings UI). Returning empty/inert values lets pi-coding-agent's
// service construction proceed without trying to enumerate or invoke
// OAuth providers.

const inertProvider = {
  id: "",
  name: "",
  describe: () => "(oauth disabled in pidroid)",
};

export const getOAuthProvider = (): undefined => undefined;
export const getOAuthProviders = (): unknown[] => [];
export const getOAuthApiKey = async (): Promise<undefined> => undefined;
export const getOAuthProviderInfoList = (): unknown[] => [];
export const registerOAuthProvider = (): void => undefined;
export const unregisterOAuthProvider = (): void => undefined;
export const resetOAuthProviders = (): void => undefined;
export const refreshOAuthToken = async (): Promise<undefined> => undefined;

// Provider-specific exports — inert but valid shapes
export const anthropicOAuthProvider = inertProvider;
export const loginAnthropic = async (): Promise<undefined> => undefined;
export const refreshAnthropicToken = async (): Promise<undefined> => undefined;

export const getGitHubCopilotBaseUrl = (): string => "";
export const githubCopilotOAuthProvider = inertProvider;
export const loginGitHubCopilot = async (): Promise<undefined> => undefined;
export const normalizeDomain = (s: string): string => s;
export const refreshGitHubCopilotToken = async (): Promise<undefined> => undefined;

export const loginOpenAICodex = async (): Promise<undefined> => undefined;
export const openaiCodexOAuthProvider = inertProvider;
export const refreshOpenAICodexToken = async (): Promise<undefined> => undefined;

export default {
  getOAuthProvider,
  getOAuthProviders,
  getOAuthApiKey,
  getOAuthProviderInfoList,
  registerOAuthProvider,
  unregisterOAuthProvider,
  resetOAuthProviders,
  refreshOAuthToken,
  anthropicOAuthProvider,
  loginAnthropic,
  refreshAnthropicToken,
  getGitHubCopilotBaseUrl,
  githubCopilotOAuthProvider,
  loginGitHubCopilot,
  normalizeDomain,
  refreshGitHubCopilotToken,
  loginOpenAICodex,
  openaiCodexOAuthProvider,
  refreshOpenAICodexToken,
};
