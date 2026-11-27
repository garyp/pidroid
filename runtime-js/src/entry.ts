import "./intl-polyfill.ts";
import * as durable from "@earendil-works/pi-durable";
import { Harness, createRegistry, AssistantEntry } from "@earendil-works/pi-durable";
import { SqliteStorage } from "@earendil-works/pi-durable/storage/sqlite";
import { createModels } from "@earendil-works/pi-ai/models";
import { anthropicProvider } from "@earendil-works/pi-ai/providers/anthropic";
import { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";
import { bind as bindModel } from "./pidroid/model.ts";
import type { ModelRequest } from "./pidroid/model.ts";
import { bind as bindSurface } from "./pidroid/surface.ts";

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

/** Test-only: one `pidroid:model` request, as extension `model-probe` makes it outside any tool call. */
export function debugModelComplete(req: ModelRequest): Promise<{ text: string }> {
  return bindModel("model-probe").complete(req);
}
/** Test-only: one `pidroid:surface` update, as extension `surface-probe` makes it outside any tool call. */
export function debugSurfaceUpdate(
  surfaceId: string,
  path: string,
  value: unknown,
  opts?: { conversationId?: string },
): Promise<{ updated: number }> {
  return bindSurface("surface-probe").update(surfaceId, path, value, opts);
}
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
