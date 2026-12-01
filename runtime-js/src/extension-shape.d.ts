import type { Extension } from "@earendil-works/pi-durable";

/** Whether `v` looks like an extension (`defineExtension`): a named object with tools, hooks or sections. */
export function isExtension(v: unknown): v is Extension;
