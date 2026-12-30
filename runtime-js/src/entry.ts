import "./intl-polyfill.ts";
import * as durable from "@earendil-works/pi-durable";
import { Harness, createRegistry, AssistantEntry } from "@earendil-works/pi-durable";
import { SqliteStorage } from "@earendil-works/pi-durable/storage/sqlite";
import { createModels } from "@earendil-works/pi-ai/models";
import { BUILTIN_FACTORIES } from "./providers.ts";
import { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";
import { bind as bindSurface } from "./pidroid/surface.ts";
import { bind as bindUi } from "./pidroid/ui.ts";
import { bind as bindDevice } from "./pidroid/device.ts";
import { bind as bindHtml } from "./pidroid/html.ts";
import { bind as bindConversations } from "./pidroid/conversations.ts";
import { bind as bindSecrets } from "./pidroid/secrets.ts";
import { bind as bindModel } from "./pidroid/model.ts";
import { bind as bindPermissions } from "./pidroid/permissions.ts";
import { bind as bindFiles } from "./pidroid/files.ts";
import { bind as bindBytes } from "./pidroid/bytes.ts";
import { bind as bindTime } from "./pidroid/time.ts";
import { bind as bindImages } from "./pidroid/images.ts";
import { bind as bindExtension } from "./pidroid/extension.ts";
import { compileUi, runtimeCatalog } from "./core/a2ui/compile.ts";
import { MAX_RENDER_DETAILS, rebuildState } from "./core/a2ui/index.ts";
import type { AgentToRendererMessage } from "@a2ui/agent";

export {
  boot,
  submit,
  resume,
  awaitPendingModels,
  setPaused,
  debugSchedulingPaused,
  debugExtensions,
  transcript,
  restartCount,
  usage,
  close,
  debugToolResults,
  debugToolDetails,
  debugToolErrors,
  debugAbort,
  debugHangClose,
  settingsForTest,
  entriesBefore,
  entriesAfter,
  entryText,
  searchConversations,
  conversationMatches,
  exportMarkdown,
  createConversation,
  models,
  checkAgent,
  configureConversation,
  setConversationFolder,
  ownFolder,
  conversationAgent,
  debugConfigureModel,
  debugCreateModelless,
  setProviders,
  refreshProviderModels,
  refreshableProviders,
  debugFailSetProviders,
  debugBootConfig,
  debugConfiguredModel,
  selectConversation,
  setConversationMeta,
  debugFork,
  debugCreateTaskOwned,
  debugSetConversationRows,
  retryConversation,
  stopConversation,
  abortAfterDiscard,
  admitSend,
  awaitSend,
  takeBack,
  withdrawnSends,
  forgetWithdrawn,
  submitUiMessage,
  noteReview,
  runExtension,
  answerRun,
  abortRuns,
  liveRuns,
  liveToolCalls,
  debugReport,
  blockedTasks,
  abortBlockedTasks,
  debugTaskStatus,
  waitingChanged,
  wakeReport,
  deliverApproval,
  deliverNotificationTap,
} from "./harness-adapter.ts";
export { installExtension, uninstallExtension } from "./extensions.ts";
import { INTERFACE_VERSION } from "./interface-version.ts";

/** The interface this JavaScript speaks (see `interface-version.ts`); the core refuses a boot when it differs from its own. */
export function interfaceVersion(): number {
  return INTERFACE_VERSION;
}
// Rust calls it when Settings → Skills changes the review record (`Agent::skills_changed`).
export { skillsChanged } from "./core/skills/index.ts";
// Rust fetches a skill from a git URL for Settings → Skills (`Agent::fetch_skill`).
export { fetchSkillSource } from "./skill-source.ts";
// Rust lists the composer's prompt templates (`Agent::prompt_templates`, plan 2f Task 2).
export { promptTemplates } from "./core/prompt-templates/index.ts";
// Rust calls them when Settings changes the MCP servers or reconnects one (`Agent::mcp_changed`, `Agent::mcp_reconnect`).
export { mcpChanged, mcpReconnect } from "./core/mcp-http/index.ts";
export { testModules, pidroidMock, runTests, checkExtensionStyle } from "./ext-test.ts";

// The bundle's own module namespaces that installed extensions import by package name (`virtualModules`)
// are defined in virtual-modules.ts, which `describeDerived` also reads (the import map); Rust serves them.
export { virtualModules } from "./virtual-modules.ts";
// Rust reads the registry, the import map, the skills and the catalog digests this build has from here, once per build;
// the tool views come from the tree's `package.json` files.
export { describeDerived } from "./derived.ts";
// Rust runs the smoke suite on a candidate build, in a sandbox runtime; `runBuiltinTool` shows that a
// tool an edit added is callable.
export { runSmoke, runBuiltinTool } from "./smoke.ts";

/**
 * Extension `ext`'s instance of `pidroid:<module>`: Rust serves `pidroid:<module>@<ext>` as a module re-exporting
 * `pidroidBind("<module>", "<ext>")`, with the name from the verified manifest (the built-ins get theirs from
 * build-plugin.mjs). An installed extension's `ui` instance also belongs to its `version`.
 */
export function pidroidBind(module: "extension" | "surface" | "device" | "html" | "model" | "ui" | "permissions" | "conversations" | "secrets" | "files" | "bytes" | "time" | "images", ext: string, version?: string): object {
  switch (module) {
    case "extension":
      return bindExtension(ext);
    case "ui":
      return bindUi(ext, version);
    case "surface":
      return bindSurface(ext);
    case "device":
      return bindDevice(ext);
    case "html":
      return bindHtml(ext);
    case "conversations":
      return bindConversations(ext);
    case "secrets":
      return bindSecrets(ext);
    case "model":
      return bindModel(ext);
    case "permissions":
      return bindPermissions(ext);
    case "files":
      return bindFiles(ext);
    case "bytes":
      return bindBytes(ext);
    case "time":
      return bindTime(ext);
    case "images":
      return bindImages(ext);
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
/** Test-only: one `pidroid:surface` `apply`, as the `a2ui` built-in's instance makes it outside any tool call. */
export function debugSurfaceApply(messages: unknown[], opts: { conversationId: string }): Promise<{ updated: number }> {
  return bindSurface("a2ui").apply(messages, opts);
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
/**
 * Test-only (P9, the `renderHistoryProbe` measurement): what one `render_ui` call costs with `renders` earlier renders
 * in its conversation, each about 64 KiB of component-dense messages (a `Column` of short `Text`s, under
 * `MAX_RENDER_DETAILS`): the canvas rebuild (`rebuildState`, wall time, its pauses for new CPU slices included) and
 * then the parse of a 32 KiB component-dense input against it, in a slice of its own, as `render_ui` runs them. The
 * renders are built before the clock starts.
 */
export async function debugRenderHistoryProbe(renders: number): Promise<{
  renders: number;
  bytes: number;
  rebuildMs: number;
  parseMs: number;
  error?: string;
}> {
  const catalogId = runtimeCatalog().transformedCatalog.id;
  const history: AgentToRendererMessage[][] = [];
  let bytes = 0;
  for (let r = 0; r < renders; r++) {
    const components: Record<string, unknown>[] = [];
    const ids: string[] = [];
    const message = () => ({
      version: "1.0",
      createSurface: { surfaceId: `h${r}`, catalogId, components: [{ id: "root", component: "Column", children: ids }, ...components] },
    });
    // Counted as it grows (one stringify per component, not per render), so building stays cheap: it runs in the
    // same CPU slice as what is timed.
    let size = JSON.stringify([message()]).length;
    for (let i = 0; ; i++) {
      const component = { id: `t${i}`, component: "Text", text: `item ${i}` };
      const grows = JSON.stringify(component).length + JSON.stringify(`t${i}`).length + 2;
      if (size + grows > MAX_RENDER_DETAILS - 512) break;
      size += grows;
      ids.push(`t${i}`);
      components.push(component);
    }
    const messages = [message()] as unknown as AgentToRendererMessage[];
    bytes += JSON.stringify(messages).length;
    history.push(messages);
  }
  // The `renderUiProbe` 32 KiB input: a `Column` of `Text`s.
  const lines: string[] = [];
  const ids: string[] = [];
  let length = 0;
  for (let i = 0; ; i++) {
    const line = `t${i} = Text("item ${i}")`;
    // Room for the root line: about 7 bytes per child id.
    if (length + line.length + 1 + (ids.length + 1) * 7 + 64 > 32 * 1024) break;
    length += line.length + 1;
    lines.push(line);
    ids.push(`t${i}`);
  }
  const ui = `<a2ui>\nsurface("big")\nroot = Column([${ids.join(", ")}])\n${lines.join("\n")}\n</a2ui>`;
  const t0 = Date.now();
  const { state } = await rebuildState(history);
  const t1 = Date.now();
  try {
    compileUi(ui, state);
    return { renders, bytes, rebuildMs: t1 - t0, parseMs: Date.now() - t1 };
  } catch (e) {
    return { renders, bytes, rebuildMs: t1 - t0, parseMs: Date.now() - t1, error: String(e).slice(0, 200) };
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
  BUILTIN_FACTORIES,
  BACKGROUND_CONTEXT,
};
