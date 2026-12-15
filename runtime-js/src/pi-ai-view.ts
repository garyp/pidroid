// The `@earendil-works/pi-ai` module an installed extension imports (build-config.json `virtualSpecs`): what it needs to
// build and wrap a model provider, as a named list. pi-ai's whole root also exports session-resource cleanup, the
// in-memory credential and models stores, `createModels`, `defaultProviderAuthContext`, the faux provider and telemetry;
// those belong to the host, so an extension gets none of them. Types are not listed: they are erased when the extension
// is compiled.
export {
  ModelsError,
  calculateCost,
  clampThinkingLevel,
  contentText,
  createAssistantMessageEventStream,
  envApiKeyAuth,
  getSupportedThinkingLevels,
  getSystemMessageText,
  hasApi,
  lazyApi,
  lazyStream,
  modelsAreEqual,
  parseJsonWithRepair,
  parseStreamingJson,
  repairJson,
  uuidv7,
} from "@earendil-works/pi-ai";
// The root declares `AssistantMessageEventStream` as a type as well as a class; the class comes from its own module.
export { AssistantMessageEventStream, EventStream } from "@earendil-works/pi-ai/utils/event-stream";
