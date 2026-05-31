import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import type { Surface } from "../agent/widgets/surface";
import type { CustomMessageLite } from "../agent/widgets/widget";
import { ChecklistWidget } from "../agent/widgets/checklist/widget";
import { reconstructItems } from "../agent/widgets/checklist/reconstruct";
import type { ChecklistItem } from "../agent/widgets/checklist/reconstruct";

interface ChecklistMessageDetails {
  listId?: string;
  items?: ChecklistItem[];
}

// PiDroid augments ExtensionAPI with registerMessageRenderer (2-arg version)
// and pi.ui toolkit. Cast through unknown to avoid conflicting with the
// upstream 3-arg MessageRenderer<T> signature (which is TUI-specific).
interface PiDroidChecklistExt {
  registerMessageRenderer(
    customType: string,
    factory: (message: CustomMessageLite, surface: Surface) => ChecklistWidget,
  ): void;
  registerCommand(
    name: string,
    def: { description: string; handler: (args: unknown, ctx: unknown) => Promise<void> },
  ): void;
  sendMessage(message: {
    customType: string;
    content: string;
    display: boolean;
    details?: unknown;
  }): void;
  ui: {
    history: () => unknown[];
    reconstructItems: typeof reconstructItems;
    ChecklistWidget: typeof ChecklistWidget;
  };
}

export function sampleChecklistFactory(pi: ExtensionAPI): void {
  const piX = pi as unknown as PiDroidChecklistExt;

  // Register a renderer that builds a live ChecklistWidget for every
  // display:true "checklist" message.  reconstructItems prefers the most
  // recent display:false snapshot so that toggles survive a worker restart.
  piX.registerMessageRenderer("checklist", (message, _surface) => {
    const details = (message.details as ChecklistMessageDetails | null) ?? {};
    const listId = details.listId ?? "";
    let items = piX.ui.reconstructItems(piX.ui.history(), listId);
    if (items.length === 0) {
      items = Array.isArray(details.items) ? (details.items as ChecklistItem[]) : [];
    }
    function persist(updated: ChecklistItem[]): void {
      piX.sendMessage({
        customType: "checklist",
        content: "",
        display: false,
        details: { listId, items: updated },
      });
    }
    return new ChecklistWidget({ listId, items }, persist);
  });

  piX.registerCommand("checklist", {
    description: "Create an interactive checklist from a comma-separated list",
    handler: async (args: unknown) => {
      const argString = typeof args === "string" ? args : "";
      const texts = argString
        .split(",")
        .map((s) => s.trim())
        .filter((s) => s.length > 0);
      if (texts.length === 0) return;
      const listId = `list-${Date.now()}`;
      const items: ChecklistItem[] = texts.map((label, i) => ({
        id: String(i + 1),
        label,
        done: false,
      }));
      const content = "Checklist:\n" + items.map((it) => `[ ] ${it.label}`).join("\n");
      piX.sendMessage({
        customType: "checklist",
        content,
        display: true,
        details: { listId, items },
      });
    },
  });
}

export default sampleChecklistFactory;
