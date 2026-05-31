import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import type { MessageRendererFactory } from "./widgets/widget";

export interface CustomEntryActionEvent {
  subKey: string;
  action: string;
  payload: unknown;
  entryId: string;
}

export type CustomEntryActionHandler = (event: CustomEntryActionEvent) => void;

const handlers = new Map<string, CustomEntryActionHandler>();
const messageRenderers = new Map<string, MessageRendererFactory>();

export function wrapPiForExtension(extensionName: string, raw: ExtensionAPI): ExtensionAPI {
  const wrapped = Object.create(Object.getPrototypeOf(raw)) as Record<string, unknown>;
  for (const key in raw) {
    wrapped[key] = (raw as unknown as Record<string, unknown>)[key];
  }

  const rawAppendEntry = raw.appendEntry.bind(raw);
  wrapped["appendEntry"] = (customType: string, data?: unknown): void => {
    if (
      data !== null &&
      typeof data === "object" &&
      "handlerSubKey" in (data as object) &&
      (data as { handlerSubKey?: unknown }).handlerSubKey !== undefined
    ) {
      const tagged = { ...(data as object), __pidroidExt: extensionName };
      rawAppendEntry(customType, tagged);
      return;
    }
    rawAppendEntry(customType, data);
  };

  // Mirror the appendEntry tagging for sendMessage: inject __pidroidExt into details
  // when details.handlerSubKey is present, so extensions don't need to hardcode it.
  type PlainSendMessage = (
    message: { customType: string; content: unknown; display: boolean; details?: unknown },
    options?: unknown,
  ) => void;
  const rawSendMessage = (raw.sendMessage as unknown as PlainSendMessage).bind(raw);
  wrapped["sendMessage"] = (
    message: { customType: string; content: unknown; display: boolean; details?: unknown },
    options?: unknown,
  ): void => {
    if (
      message.details !== undefined &&
      message.details !== null &&
      typeof message.details === "object" &&
      "handlerSubKey" in (message.details as object) &&
      (message.details as { handlerSubKey?: unknown }).handlerSubKey !== undefined
    ) {
      const taggedDetails = { ...(message.details as object), __pidroidExt: extensionName };
      rawSendMessage({ ...message, details: taggedDetails }, options);
      return;
    }
    rawSendMessage(message, options);
  };

  wrapped["onCustomEntryAction"] = (handler: CustomEntryActionHandler): void => {
    if (handlers.has(extensionName)) {
      console.warn(
        `[pidroid] extension '${extensionName}' re-registered onCustomEntryAction; replacing previous handler (last-write-wins).`,
      );
    }
    handlers.set(extensionName, handler);
  };

  wrapped["registerMessageRenderer"] = (customType: string, renderer: MessageRendererFactory): void => {
    if (messageRenderers.has(customType)) {
      console.warn(
        `[pidroid] extension '${extensionName}' re-registered renderer for '${customType}' (last-write-wins).`,
      );
    }
    messageRenderers.set(customType, renderer);
  };

  return wrapped as unknown as ExtensionAPI;
}

export function takeRegisteredRenderers(): Array<[string, MessageRendererFactory]> {
  return [...messageRenderers.entries()];
}

export function dispatchCustomEntryAction(
  extensionName: string,
  event: CustomEntryActionEvent,
): void {
  const handler = handlers.get(extensionName);
  if (!handler) {
    console.warn(
      `[pidroid] no custom_entry_action handler for extension '${extensionName}' (subKey='${event.subKey}', action='${event.action}'). Dropping.`,
    );
    return;
  }
  try {
    handler(event);
  } catch (err) {
    console.error(
      `[pidroid] custom_entry_action handler for extension '${extensionName}' threw:`,
      err,
    );
  }
}

export function _resetForTests(): void {
  handlers.clear();
  messageRenderers.clear();
}
