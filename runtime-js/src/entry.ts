import "./intl-polyfill.ts";
import * as durable from "@earendil-works/pi-durable";
import { Harness, createRegistry, AssistantEntry } from "@earendil-works/pi-durable";
import { SqliteStorage } from "@earendil-works/pi-durable/storage/sqlite";
import { createModels } from "@earendil-works/pi-ai/models";
import { anthropicProvider } from "@earendil-works/pi-ai/providers/anthropic";
import { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";

export {
  boot,
  submit,
  resume,
  transcript,
  restartCount,
  usage,
  close,
  debugToolResults,
  debugToolDetails,
  debugAbort,
  debugHangClose,
  settingsForTest,
  entriesBefore,
} from "./harness-adapter.ts";
export { deliverApproval } from "./approvals.ts";
export { encode as boundaryEncode, decode as boundaryDecode } from "./boundary.ts";
export * as a2ui from "@a2ui/agent";

// Referenced so the bundler keeps these in the output.
export const upstream = {
  durable,
  Harness,
  createRegistry,
  AssistantEntry,
  SqliteStorage,
  createModels,
  anthropicProvider,
  BACKGROUND_CONTEXT,
};
