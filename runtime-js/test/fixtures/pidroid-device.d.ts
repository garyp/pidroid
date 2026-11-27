// `pidroid:device` for type-checking the bundled example (agent-docs/examples/extensions/ask-before-sharing.ts) until
// the module exists: its interface as plan 1d Task 9 specifies it. Task 9 declares it in src/pidroid/modules.d.ts
// and deletes this file (test/resources.test.mjs then stops passing it to tsc).
declare module "pidroid:device" {
  import type { Context } from "@earendil-works/chord/context";
  export const ext: string;
  export function share(
    args: { path: string } | { text: string; title?: string },
    context?: Context,
  ): Promise<{ shown: string }>;
  export function notify(
    args: { title: string; text: string; conversationId?: string },
    context?: Context,
  ): Promise<{ shown: string }>;
}
