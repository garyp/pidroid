// The `user-instructions` core module (plan 1d Task 6, F1): the `user_instructions` system-prompt section, carrying
// the user's standing instructions. Pi Durable renders the selected extensions' sections before each request and
// resends only what changed (README "System Prompt"), so the section re-reads the text through the read-only
// `user_instructions_get` host function every time and a change in Settings reaches the next request. The text
// lives outside the VFS (`<data>/config/instructions.md`): the agent can read it only through this section and has
// no way to write it. Durable's own `instructions` (README "Per-Conversation Agent") are per conversation and set
// through `configure()`, so they are not the user-global, Settings-only text this needs (upstream-pi.md §2.3).
import { defineExtension, section } from "@earendil-works/pi-durable";
import { hostCall } from "../../host.ts";

/** The most UTF-8 bytes of instructions the section carries (32 KiB); the rest is cut. */
export const MAX_INSTRUCTIONS_BYTES = 32 * 1024;

/** The section's lead (tagged: rendered as `<user_instructions>…</user_instructions>`). */
export const LEAD =
  "The user's standing instructions (the user edits them in PiDroid's Settings). Follow them unless they conflict with a request in the conversation:\n\n";

/** The line appended to instructions cut at the cap. */
export const CUT_LINE = "[cut at 32 KiB]";

/** `text` cut to at most `max` UTF-8 bytes, on a character boundary; `cut` says whether anything was dropped. */
export function cutUtf8(text: string, max: number): { text: string; cut: boolean } {
  let bytes = 0;
  let i = 0;
  for (const ch of text) {
    const cp = ch.codePointAt(0) ?? 0;
    const n = cp < 0x80 ? 1 : cp < 0x800 ? 2 : cp < 0x10000 ? 3 : 4;
    if (bytes + n > max) return { text: text.slice(0, i), cut: true };
    bytes += n;
    i += ch.length;
  }
  return { text, cut: false };
}

/** The section's text for the instructions `text`, or `undefined` (no section) when there are none. */
export function instructionsSection(text: string): string | undefined {
  if (text === "") return undefined;
  const { text: kept, cut } = cutUtf8(text, MAX_INSTRUCTIONS_BYTES);
  return LEAD + (cut ? `${kept}\n${CUT_LINE}` : kept);
}

/** Reads the instructions and renders the section; a host error renders nothing. */
async function render(): Promise<string | undefined> {
  try {
    const { text } = await hostCall<{ text: unknown }>("user_instructions_get", {});
    return typeof text === "string" ? instructionsSection(text) : undefined;
  } catch {
    return undefined;
  }
}

export const UserInstructions = defineExtension({
  name: "user-instructions",
  sections: [section("user_instructions", render)],
});
