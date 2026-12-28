// The `working-folder` core module: names the conversation's folder (Pi Durable's agent `cwd`), so the model knows where
// relative paths resolve and, in a conversation's own folder, where to put files that should outlive it. `/workspace`
// gets no line; the other sections already describe it. As Pi Durable's `test/examples/25-coding-agent.ts` `cwd`
// section, it reads `input.env.cwd`, so it follows a change of folder from the next request.
import { defineExtension, section } from "@earendil-works/pi-durable";
import { isConversationFolder } from "../../conversation-folder.ts";
import { DEFAULT_CWD } from "../../vfs-env.ts";

const SHARING =
  " Other conversations' folders are beside it. Put files to keep or share between conversations at the top of " +
  "/workspace or in /files.";

function render(input: { env?: { cwd: string } | undefined }): string | undefined {
  const cwd = input.env?.cwd;
  if (cwd === undefined || cwd === DEFAULT_CWD) return undefined;
  return `Working folder: ${cwd}. Relative paths in tools resolve here.${isConversationFolder(cwd) ? SHARING : ""}`;
}

export const WorkingFolder = defineExtension({
  name: "working-folder",
  sections: [section("working_folder", render)],
});
