import type { Extension } from "@earendil-works/pi-durable";
import type { PiDroidExtension } from "./pidroid/extension.ts";

/** The mark of what `definePiDroidExtension` returns. */
export const DEFINED: unique symbol;

/** Whether `v` looks like a Pi Durable extension (`defineExtension`): a named object with tools, hooks or sections. */
export function isExtension(v: unknown): v is Extension;

/** What an entry module exports, as one object; `undefined` when it exports no extension, or several. */
export function extensionObjectOf(namespace: object): PiDroidExtension | undefined;
