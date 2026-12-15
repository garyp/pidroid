// The `working-folder` extension: one line naming the conversation's folder (Pi Durable's agent `cwd`, which the user
// picks), so the model knows where relative paths resolve. The default `/workspace` gets no line; the other sections
// already describe it. As Pi Durable's `test/examples/25-coding-agent.ts` `cwd` section, it reads `input.env.cwd`, so
// it follows a change of folder from the next request.
import { defineExtension, section } from "@earendil-works/pi-durable";
import { DEFAULT_CWD } from "../../vfs-env.ts";

function render(input: { env?: { cwd: string } | undefined }): string | undefined {
  const cwd = input.env?.cwd;
  if (cwd === undefined || cwd === DEFAULT_CWD) return undefined;
  return `Working folder: ${cwd}. Relative paths in tools resolve here.`;
}

export const WorkingFolder = defineExtension({
  name: "working-folder",
  sections: [section("working_folder", render)],
});
