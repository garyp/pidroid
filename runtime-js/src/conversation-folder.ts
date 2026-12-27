// A conversation's own folder: `/workspace/conversations/<date>-<conversation id>`, the folder (Pi Durable's agent
// `cwd`) a new conversation starts in unless the user picks one. It keeps the files of different conversations apart
// for tidiness only: every conversation may read and write all of `/workspace`. The conversation's id in the name
// tells its own folder from another's (the app reads it too: `ui/lib/app_catalog.dart`).
//
// The folder is made at its first use, so a conversation nothing is sent to leaves none. It can also go missing
// later: a backup leaves `/workspace` out, so a restore empties it, and the agent can delete it. Pi Durable builds a
// conversation's environment for each tool call and prompt section (`HarnessOptions.env`), a scheduled run's
// included, so the environment makes it there. The path's form alone decides: a folder the user
// picked that has it (another conversation's own folder) is made again too, and any other stays missing
// (docs/superpowers/specs/2026-12-15-pidroid-v2-conversation-folder-design.md, D6).
import type { Context } from "@earendil-works/chord/context";
import { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";
import { hostCall } from "./host.ts";
import { DEFAULT_CWD, VfsExecutionEnv, vfsEnv } from "./vfs-env.ts";

const OWN_FOLDER = /^\/workspace\/conversations\/\d{4}-\d{2}-\d{2}-\d+$/;

/** The own folder of conversation `id`, created on `date` (`YYYY-MM-DD`). */
export function conversationFolder(date: string, id: string): string {
  return `/workspace/conversations/${date}-${id}`;
}

/** Whether `path` is some conversation's own folder (not one inside it). */
export function isConversationFolder(path: string): boolean {
  return OWN_FOLDER.test(path);
}

/** Today's date on the phone (`YYYY-MM-DD`), in its time zone. */
export async function localDate(): Promise<string> {
  return (await hostCall<{ date: string }>("time_now", {})).date;
}

/**
 * Makes `folder` when it is a conversation's own folder and is missing. One that cannot be made is left missing: what
 * uses it reports that.
 */
async function ensureConversationFolder(folder: string): Promise<void> {
  if (!isConversationFolder(folder)) return;
  const env = new VfsExecutionEnv(DEFAULT_CWD);
  const there = await env.exists(folder, BACKGROUND_CONTEXT);
  if (there.ok && !there.value) await env.createDir(folder, { recursive: true }, BACKGROUND_CONTEXT);
}

/** `HarnessOptions.env`: `vfsEnv`, with the conversation's own folder there. */
export async function conversationEnv(target: { cwd?: string | null }, context: Context): Promise<VfsExecutionEnv> {
  const env = vfsEnv(target, context);
  await ensureConversationFolder(env.cwd);
  return env;
}
