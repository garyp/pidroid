// The `fs-tools` extension: upstream `read`, `write` and `edit`, used as-is (spec §7.7). They work on the
// conversation's environment, which is `VfsExecutionEnv` (`HarnessOptions.env`); there is no `bash`.
import { defineExtension } from "@earendil-works/pi-durable";
import { createEditTool, createReadTool, createWriteTool } from "@earendil-works/pi-durable/tools";

export const FsTools = defineExtension({ name: "fs-tools", tools: [createReadTool(), createWriteTool(), createEditTool()] });
