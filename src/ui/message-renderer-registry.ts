/**
 * message-renderer-registry.ts — extension-registered custom message renderers
 *
 * Design spec §7.1: `pi.registerMessageRenderer(type, fn)` lets extensions
 * register renderers for custom message kinds. This module holds the singleton
 * registry. Extensions call registerMessageRenderer at load time; the
 * MessageList dispatcher calls getMessageRenderer at render time.
 *
 * Re-registering the same type replaces the previous renderer (last-write-wins).
 * The registry lives for the page lifetime — there is no unregister API.
 */
import type React from "react";

export type CustomRenderer = (data: unknown, entryId: string) => React.ReactNode;

const registry = new Map<string, CustomRenderer>();

export function registerMessageRenderer(type: string, renderer: CustomRenderer): void {
  registry.set(type, renderer);
}

export function getMessageRenderer(type: string): CustomRenderer | undefined {
  return registry.get(type);
}
