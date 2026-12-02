import "./intl-polyfill.ts";
import * as durable from "@earendil-works/pi-durable";
import { Harness, createRegistry, AssistantEntry } from "@earendil-works/pi-durable";
import { SqliteStorage } from "@earendil-works/pi-durable/storage/sqlite";
import { createModels } from "@earendil-works/pi-ai/models";
import { anthropicProvider } from "@earendil-works/pi-ai/providers/anthropic";
import { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";
import * as durableTools from "@earendil-works/pi-durable/tools";
import * as schema from "@earendil-works/pi-schema";
import * as chordContext from "@earendil-works/chord/context";
import * as a2uiAgent from "@a2ui/agent";
import { bind as bindSurface } from "./pidroid/surface.ts";
import { bind as bindDevice } from "./pidroid/device.ts";
import { bind as bindHtml } from "./pidroid/html.ts";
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
  models,
  checkAgent,
  configureConversation,
  debugConfigureModel,
  selectConversation,
  setConversationMeta,
  debugFork,
  debugCreateTaskOwned,
  debugSetConversationRows,
  retryConversation,
  submitUiMessage,
  debugReport,
  blockedTasks,
  abortBlockedTasks,
  debugTaskStatus,
  waitingChanged,
} from "./harness-adapter.ts";
export { deliverApproval } from "./approvals.ts";
export { installExtension, uninstallExtension } from "./extensions.ts";
export { testModules, pidroidMock, runTests } from "./ext-test.ts";

/**
 * The bundle's own module namespaces that installed extensions import by package name (plan 2a Task 7), as
 * pi-coding-agent 1.7.0 gives its extensions the host's bundled modules (`VIRTUAL_MODULES`,
 * `dist/core/extensions/virtual-modules.js`): Rust serves `import … from "<spec>"` as a module re-exporting
 * `virtualModules["<spec>"]`, so an extension's `ToolTask` or `defineTool` is the Harness's own. build.mjs writes each
 * spec's export names to `dist/import-map.json`, which Rust embeds.
 */
export const virtualModules: Record<string, object> = Object.freeze({
  "@earendil-works/pi-durable": durable,
  "@earendil-works/pi-durable/tools": durableTools,
  "@earendil-works/pi-schema": schema,
  "@earendil-works/chord/context": chordContext,
  "@a2ui/agent": a2uiAgent,
});

/**
 * Extension `ext`'s instance of `pidroid:<module>`: Rust serves `pidroid:<module>@<ext>` as a module re-exporting
 * `pidroidBind("<module>", "<ext>")`, with the name from the verified manifest (the built-ins get theirs from
 * build-plugin.mjs).
 */
export function pidroidBind(module: "surface" | "device" | "html", ext: string): object {
  switch (module) {
    case "surface":
      return bindSurface(ext);
    case "device":
      return bindDevice(ext);
    case "html":
      return bindHtml(ext);
    default:
      throw new Error(`unknown module pidroid:${String(module)}`);
  }
}
/** Test-only: one `pidroid:surface` update, as the `a2ui` built-in's instance makes it outside any tool call. */
export function debugSurfaceUpdate(
  surfaceId: string,
  path: string,
  value: unknown,
  opts?: { conversationId?: string },
): Promise<{ updated: number }> {
  return bindSurface("a2ui").update(surfaceId, path, value, opts);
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
