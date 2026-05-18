// Stub for @earendil-works/pi-ai/oauth — exports the symbols pi-coding-agent's bundler needs.
// PiDroid doesn't use the actual OAuth package in Phase 4a; calls throw clearly.

const notAvailable = (name: string): ((...args: unknown[]) => never) =>
  (..._args: unknown[]): never => {
    throw new Error(`pi-ai/oauth.${name} is not available in PiDroid's WebView runtime`);
  };

export const getOAuthProvider = notAvailable("getOAuthProvider");
export const getOAuthProviders = notAvailable("getOAuthProviders");
export const getOAuthApiKey = notAvailable("getOAuthApiKey");
export const getOAuthProviderInfoList = notAvailable("getOAuthProviderInfoList");
export const registerOAuthProvider = notAvailable("registerOAuthProvider");
export const unregisterOAuthProvider = notAvailable("unregisterOAuthProvider");
export const resetOAuthProviders = notAvailable("resetOAuthProviders");
export const refreshOAuthToken = notAvailable("refreshOAuthToken");

// Provider-specific exports
export const anthropicOAuthProvider = notAvailable("anthropicOAuthProvider");
export const loginAnthropic = notAvailable("loginAnthropic");
export const refreshAnthropicToken = notAvailable("refreshAnthropicToken");

export const getGitHubCopilotBaseUrl = notAvailable("getGitHubCopilotBaseUrl");
export const githubCopilotOAuthProvider = notAvailable("githubCopilotOAuthProvider");
export const loginGitHubCopilot = notAvailable("loginGitHubCopilot");
export const normalizeDomain = notAvailable("normalizeDomain");
export const refreshGitHubCopilotToken = notAvailable("refreshGitHubCopilotToken");

export const loginOpenAICodex = notAvailable("loginOpenAICodex");
export const openaiCodexOAuthProvider = notAvailable("openaiCodexOAuthProvider");
export const refreshOpenAICodexToken = notAvailable("refreshOpenAICodexToken");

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
