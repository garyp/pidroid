// The `status-line` built-in: the model segment of the app's status row, `[provider] <folder> · <model> · <level>
// · <context used>`. Tapping it opens the app's model picker (`openModelPicker`, a function of the `pidroid-app`
// catalog, the default of slot surfaces).
//
// The segment binds only `/app/conversation/*`, the data the app writes from the shown conversation's live state, so
// the one surface is set once, in the global scope, and never updated: a model or context change moves the text
// without the extension running. `harness-adapter.ts` `boot` calls `setStatusSegment` on every boot, which works with
// no conversation open and refreshes the surface on a restarted runtime.
//
// `tools: []` is there because the build's built-in check (`src/extension-shape.js`) only recognises an extension that
// has a tools, hooks, sections, wraps or tasks array. The built-in adds no tool and no prompt section.
import { defineExtension } from "@earendil-works/pi-durable";
import { setSlot } from "pidroid:ui";

export const StatusLine = defineExtension({ name: "status-line", tools: [] });

/** The `/app` field `name` as an A2UI binding. */
const app = (name: string) => ({ "@path": `/app/conversation/${name}` });

/**
 * The text of the line: the folder (with its separator, empty when the conversation has no folder), the model and, once
 * the conversation has an agent, the thinking level and context use (`app_catalog.dart` `appData`). A screen reader
 * gets the row's `statusSpoken` in its place, which says the same in words with the exact token counts.
 */
const LINE = {
  "@call": "formatString",
  args: { value: "${/app/conversation/folderPrefix}${/app/conversation/modelLabel}${/app/conversation/statsSuffix}" },
};

const HIDDEN = { hidden: true };

const SEGMENT = {
  components: [
    {
      id: "root",
      component: "Button",
      variant: "borderless",
      child: "row",
      action: { functionCall: { "@call": "openModelPicker", args: {} } },
    },
    {
      id: "row",
      component: "Row",
      align: "center",
      children: ["provider", "line"],
      "@accessibility": { label: app("statusSpoken") },
    },
    { id: "provider", component: "Text", variant: "caption", text: app("providerLabel"), "@accessibility": HIDDEN },
    { id: "line", component: "Text", variant: "caption", text: LINE, "@accessibility": HIDDEN },
  ],
};

/** Puts the model segment in the status slot of every conversation. */
export async function setStatusSegment(): Promise<void> {
  await setSlot("status", "model", SEGMENT);
}
