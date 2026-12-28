// Written for PiDroid 2.4.0: the provider is found by being exported.
import { defineExtension } from "@earendil-works/pi-durable";
import { createProvider } from "@earendil-works/pi-ai/models";
import { openAICompletionsApi } from "@earendil-works/pi-ai/api/openai-completions.lazy";

export const provider = createProvider({
  id: "ext-old",
  name: "Old",
  baseUrl: "https://ext.test/v1",
  auth: { apiKey: { name: "Free", resolve: async () => ({ auth: { apiKey: "keyless", headers: { Authorization: null } } }) } },
  models: [],
  api: openAICompletionsApi(),
});

export const Old = defineExtension({ name: "provider", tools: [] });
