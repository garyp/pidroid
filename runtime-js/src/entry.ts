import "./intl-polyfill.ts";
import * as durable from "@earendil-works/pi-durable";
import { Harness, createRegistry, AssistantEntry } from "@earendil-works/pi-durable";
import { SqliteStorage } from "@earendil-works/pi-durable/storage/sqlite";
import { createModels } from "@earendil-works/pi-ai/models";
import { anthropicProvider } from "@earendil-works/pi-ai/providers/anthropic";
import { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";
import { bind as bindSurface } from "./pidroid/surface.ts";
import { compileUi } from "./builtins/a2ui/compile.ts";

export {
  boot,
  submit,
  resume,
  setPaused,
  debugSchedulingPaused,
  debugExtensions,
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
  createConversation,
  selectConversation,
  setConversationMeta,
  debugFork,
  debugCreateTaskOwned,
  debugSetConversationRows,
  retryConversation,
  submitUiMessage,
  debugReport,
} from "./harness-adapter.ts";
export { deliverApproval } from "./approvals.ts";
/** Test-only: one `pidroid:surface` update, as extension `surface-probe` makes it outside any tool call. */
export function debugSurfaceUpdate(
  surfaceId: string,
  path: string,
  value: unknown,
  opts?: { conversationId?: string },
): Promise<{ updated: number }> {
  return bindSurface("surface-probe").update(surfaceId, path, value, opts);
}
/** Test-only: `render_ui`'s parse (`compileUi`) of `ui`, timed inside the runtime (the `renderUiProbe` measurement). */
export function debugCompileUi(ui: string): { ms: number; messages?: number; error?: string } {
  const t0 = Date.now();
  try {
    const { messages } = compileUi(ui);
    return { ms: Date.now() - t0, messages: messages.length };
  } catch (e) {
    return { ms: Date.now() - t0, error: String(e).slice(0, 200) };
  }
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
