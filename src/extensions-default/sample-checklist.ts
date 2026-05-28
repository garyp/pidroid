import type { ExtensionAPI, ExtensionContext } from "@earendil-works/pi-coding-agent";

interface ChecklistItem {
  id: number;
  text: string;
  done: boolean;
}

interface PiDroidExtensionAPI extends ExtensionAPI {
  onCustomEntryAction(
    handler: (event: { subKey: string; action: string; payload: unknown; entryId: string }) => void,
  ): void;
}

export function sampleChecklistFactory(pi: ExtensionAPI): void {
  const piX = pi as PiDroidExtensionAPI;
  const lists = new Map<string, ChecklistItem[]>();

  const emit = (subKey: string): void => {
    const items = lists.get(subKey);
    if (!items) return;
    const content =
      `Checklist '${subKey}':\n` +
      items.map((i) => `[${i.done ? "x" : " "}] ${i.text}`).join("\n");
    piX.sendMessage({
      customType: "checklist",
      content,
      display: true,
      details: {
        items: items.map((i) => ({ id: i.id, text: i.text, done: i.done })),
        title: subKey,
        handlerSubKey: subKey,
        // __pidroidExt injected automatically by wrapPiForExtension
      },
    });
  };

  const reconstruct = (ctx: ExtensionContext): void => {
    lists.clear();
    const branch = ctx.sessionManager.getBranch();
    for (const entry of branch) {
      const e = entry as {
        type?: string;
        customType?: string;
        details?: { items?: ChecklistItem[]; handlerSubKey?: string; __pidroidExt?: string };
      };
      if (e.type !== "custom_message") continue;
      if (e.customType !== "checklist") continue;
      if (e.details?.__pidroidExt !== "sample-checklist") continue;
      const subKey = e.details?.handlerSubKey;
      if (!subKey || !Array.isArray(e.details?.items)) continue;
      lists.set(subKey, e.details.items.map((i) => ({ id: i.id, text: i.text, done: i.done })));
    }
  };

  piX.on("session_start", async (_event, ctx) => reconstruct(ctx));
  piX.on("session_tree", async (_event, ctx) => reconstruct(ctx));

  piX.onCustomEntryAction((event) => {
    if (event.action !== "toggle") return;
    const items = lists.get(event.subKey);
    if (!items) return;
    const itemId = (event.payload as { itemId?: number })?.itemId;
    if (itemId === undefined) return;
    const item = items.find((i) => i.id === itemId);
    if (!item) return;
    item.done = !item.done;
    emit(event.subKey);
  });

  piX.registerCommand("checklist", {
    description: "Create an interactive checklist from a comma-separated list",
    handler: async (args: unknown, _ctx: ExtensionContext) => {
      const argString = typeof args === "string" ? args : "";
      const texts = argString
        .split(",")
        .map((s) => s.trim())
        .filter((s) => s.length > 0);
      if (texts.length === 0) return;
      const subKey = `list-${Date.now()}`;
      const items: ChecklistItem[] = texts.map((text, i) => ({ id: i + 1, text, done: false }));
      lists.set(subKey, items);
      emit(subKey);
    },
  });
}

export default sampleChecklistFactory;
