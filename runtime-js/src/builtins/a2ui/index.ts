// The `a2ui` built-in (plan 1d Task 5): `render_ui` shows agent UI, `update_surface_data` refreshes surfaces the user
// pinned to Home. It adds no prompt section: the `a2ui` skill (skill.ts), listed by the `docs` built-in's `skills`
// section, teaches the model the Express syntax when it wants to draw UI.
//
// `render_ui` validates once, with upstream's Express `parseResponse` (compile.ts `compileUi`, 1d-R17). A failure is an
// error result carrying upstream's message verbatim, so the model can repair the block: upstream's validation-retry
// loop (`a2ui/docs/site/src/content/docs/guides/agent-integration.mdx`, "Non-streaming generation and validation
// retry"). `validatePayload` stays for payloads with no parser (tool views at build time, Task 13).
import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import type { ToolExecutionResult } from "@earendil-works/pi-durable";
import { obj, str, unknown } from "@earendil-works/pi-schema";
import { update } from "pidroid:surface";
import { MAX_UI_JSON, utf8Length } from "../../ui-feed.ts";
import { MAX_UI_INPUT, capErrorText, compileUi } from "./compile.ts";

/** The largest serialized `render_ui` details: `MAX_UI_JSON` less room for the version stamp (F13). */
export const MAX_RENDER_DETAILS = MAX_UI_JSON - 256;

/** An error result with `text` for the model (details: only the stamp). */
function failure(text: string): ToolExecutionResult {
  return { output: [{ type: "text", text }], isError: true };
}

const renderUi = defineTool({
  name: "render_ui",
  description: "Show UI. Read the a2ui skill (/resources/skills/a2ui/SKILL.md) before the first call.",
  parameters: obj({
    ui: str({ description: "One A2UI Express block: <a2ui> … </a2ui>." }),
  }),
  replay: "safe",
  execute: async args => {
    const inputBytes = utf8Length(args.ui);
    if (inputBytes > MAX_UI_INPUT) return failure(`UI too large: ${inputBytes} bytes of input (at most ${MAX_UI_INPUT}).`);
    let compiled: ReturnType<typeof compileUi>;
    try {
      compiled = compileUi(args.ui);
    } catch (e) {
      // Upstream's message, verbatim up to the cap: it can quote the input (Review Focus 1).
      return failure(capErrorText(e instanceof Error ? e.message : String(e)));
    }
    const details = { messages: compiled.messages, surfaceIds: compiled.surfaceIds };
    const bytes = utf8Length(JSON.stringify(details));
    if (bytes > MAX_RENDER_DETAILS) return failure(`UI too large: ${bytes} bytes (at most ${MAX_RENDER_DETAILS}).`);
    return {
      output: [{ type: "text", text: `Shown: ${compiled.surfaceIds.join(", ")}.` }],
      details: details as unknown as ToolExecutionResult["details"],
    };
  },
});

const updateSurfaceData = defineTool({
  name: "update_surface_data",
  description:
    "Refresh the data of a surface the user pinned to Home: sets value at path (a JSON Pointer; \"/\" replaces the " +
    "whole data model) in every pinned surface made with this surfaceId. The components do not change.",
  parameters: obj({
    surfaceId: str({ description: "The surfaceId the surface was rendered with." }),
    path: str({ description: 'A JSON Pointer into the surface\'s data model, such as "/items/0/done".' }),
    value: unknown({ description: "The new JSON value at path." }),
  }),
  replay: "safe",
  execute: async (args, _api, context) => {
    // TODO(Task 16): pass conversationId, so only this conversation's pins change (F12).
    const { updated } = await update(args.surfaceId, args.path, args.value, undefined, context);
    return { output: [{ type: "text", text: `Updated ${updated} pinned surface(s).` }] };
  },
});

export const A2ui = defineExtension({ name: "a2ui", tools: [renderUi, updateSurfaceData] });
