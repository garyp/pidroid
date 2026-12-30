import * as durable from "@earendil-works/pi-durable";
import * as durableTools from "@earendil-works/pi-durable/tools";
import * as schema from "@earendil-works/pi-schema";
import * as chordContext from "@earendil-works/chord/context";
import * as a2uiAgent from "@a2ui/agent";
import * as piAi from "./pi-ai-view.ts";
import * as piAiModels from "@earendil-works/pi-ai/models";
import * as anthropicMessagesApi from "@earendil-works/pi-ai/api/anthropic-messages.lazy";
import * as openAICompletionsApi from "@earendil-works/pi-ai/api/openai-completions.lazy";
import * as openAIResponsesApi from "@earendil-works/pi-ai/api/openai-responses.lazy";
import * as nodePath from "node:path";

/**
 * The bundle's own module namespaces that installed extensions import by package name, as
 * pi-coding-agent 1.8.0 gives its extensions the host's bundled modules (`VIRTUAL_MODULES`,
 * `dist/core/extensions/virtual-modules.js`): Rust serves `import … from "<spec>"` as a module re-exporting
 * `virtualModules["<spec>"]`, so an extension's `ToolTask` or `defineTool` is the Harness's own. `describeDerived().importMap` lists each
 * spec's export names, which Rust keeps in the build's `derived.json`.
 *
 * The pi-ai entries are what an extension needs to export a model provider: `createProvider`, `envApiKeyAuth` and an
 * API's stream implementation. pi-coding-agent serves pi-ai's `models` the same way; the root is a curated view
 * (`pi-ai-view.ts`), not the whole of pi-ai's root. Each `api/*.lazy`
 * module only wraps a dynamic `import()` of its API, which the build keeps in a chunk that loads on the API's first
 * request, so listing one adds no SDK to the entry. These are pi-ai's own modules: PiDroid's provider set and
 * credential store are not among them, and a key in JS is only a placeholder that egress swaps for the real one.
 *
 * `node:path` is the one Node module an extension may import ([`node-shims/path.ts`](node-shims/path.ts)).
 */
export const virtualModules: Record<string, object> = Object.freeze({
  "@earendil-works/pi-durable": durable,
  "@earendil-works/pi-durable/tools": durableTools,
  "@earendil-works/pi-schema": schema,
  "@earendil-works/chord/context": chordContext,
  "@a2ui/agent": a2uiAgent,
  "@earendil-works/pi-ai": piAi,
  "@earendil-works/pi-ai/models": piAiModels,
  "@earendil-works/pi-ai/api/anthropic-messages.lazy": anthropicMessagesApi,
  "@earendil-works/pi-ai/api/openai-completions.lazy": openAICompletionsApi,
  "@earendil-works/pi-ai/api/openai-responses.lazy": openAIResponsesApi,
  "node:path": nodePath,
});

