// `pidroid:extension`: a PiDroid extension is a value made by `definePiDroidExtension`, exported as its entry module's
// default and registered by the runtime (src/extensions.ts, the built-ins: src/builtins/install.ts). Making one does
// nothing else (spec docs/superpowers/specs/2026-12-27-extension-objects-design.md §3, §4.1).
//
// The result holds the Pi Durable extension apart from PiDroid's parts. Everything but those parts goes, unread, to
// upstream's `defineExtension`, so a field Pi Durable adds passes through.
import { defineExtension } from "@earendil-works/pi-durable";
import type { Extension } from "@earendil-works/pi-durable";
import type { Provider } from "@earendil-works/pi-ai/models";
import type { Permissions } from "../computed-permissions.ts";
import { DEFINED } from "../extension-shape.js";
import type { ActionHandler, CommandSpec, SlotSurface } from "./ui.ts";

/** Where a slot surface shows. */
export type SlotName = "status" | "statusLine" | "aboveComposer" | "belowComposer";

/** A surface every conversation shows, set at each load under `key` in `slot`; `order` sorts it in the slot. */
export type SlotDeclaration = { slot: SlotName; key: string; surface: SlotSurface; order?: number };

/** What PiDroid takes besides Pi Durable's extension fields. */
export type PiDroidParts = {
  /** Commands the user runs from the composer's `/` sheet, by name. */
  commands?: Record<string, CommandSpec>;
  /** Runs on each tap on one of the extension's slot surfaces. */
  onAction?: ActionHandler;
  slots?: SlotDeclaration[];
  /** Model providers, one for each id the manifest's `pidroid.providers` declares. */
  providers?: Provider[];
  /** Computed permissions, by tool: the tools the manifest's `pidroid.declares` lists. */
  permissions?: Permissions;
};

export type PiDroidExtension = { extension: Extension } & PiDroidParts;

export function definePiDroidExtension(spec: Extension & PiDroidParts): PiDroidExtension {
  const { commands, onAction, slots, providers, permissions, ...upstream } = spec;
  const parts = { commands, onAction, slots, providers, permissions };
  const object = {
    extension: defineExtension(upstream),
    ...(Object.fromEntries(Object.entries(parts).filter(([, value]) => value !== undefined)) as PiDroidParts),
  };
  return Object.defineProperty(object, DEFINED, { value: true });
}

/** `pidroid:extension` as extension `ext` imports it. */
export function bind(ext: string): { readonly ext: string; definePiDroidExtension: typeof definePiDroidExtension } {
  return { ext, definePiDroidExtension };
}
