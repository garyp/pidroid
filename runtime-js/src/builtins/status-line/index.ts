// The `status-line` built-in: the model segment of the app's status row, `[provider] <folder> · <model> · <level>
// · <context used>`. Tapping it opens the app's model picker (`openModelPicker`, a function of the `pidroid-app`
// catalog, the default of slot surfaces).
//
// The segment binds only `/app/conversation/*`, the data the app writes from the shown conversation's live state, so
// the one surface is declared (`slots`), in the global scope, and never updated: a model or context change moves the
// text without the extension running. It is set on every boot, which works with no conversation open and refreshes the
// surface on a restarted runtime.
import { definePiDroidExtension } from "pidroid:extension";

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

export default definePiDroidExtension({
  name: "status-line",
  tools: [],
  slots: [{ slot: "status", key: "model", surface: SEGMENT }],
});
