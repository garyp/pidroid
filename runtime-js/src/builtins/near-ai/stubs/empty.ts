// Stands in for `openai` and `@anthropic-ai/sdk` in `@nearai/inference-sdk`'s bundle. The SDK's own chat clients
// (which use them) are not called: the provider sends requests itself, through pi-ai. Using one throws.
class Unavailable {
  constructor() {
    throw new Error("not available in PiDroid: NEAR AI requests go through the provider");
  }
}
export default Unavailable;
export const APIError = Unavailable;
export const AnthropicError = Unavailable;
export const OpenAI = Unavailable;
export const Anthropic = Unavailable;
