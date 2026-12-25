// The `fs-tools` extension: upstream `read`, `write` and `edit`, used as-is (spec §7.7), and PiDroid's `delete_file` and
// `move_file`. They work on the conversation's environment, which is `VfsExecutionEnv` (`HarnessOptions.env`); there is no
// `bash`.
//
// Why `delete_file` and `move_file` are our own: neither pi-durable 1.11.0 (`dist/tools/`) nor pi-coding-agent 1.11.0
// (`dist/core/tools/`) ships one. `delete_file` is `ExecutionEnv.remove`; `move_file` is `VfsExecutionEnv.moveFile`, because
// `ExecutionEnv.renameFile` replaces its destination.
//
// `read` gets the host-backed image processor (plan 1d Task 11, 1d-R25; pi-durable README "Tools":
// `createReadTool({ images })`), so it decodes, orients, converts and shrinks images instead of refusing large ones.
// Upstream's `read` then reads an image whole into the JS heap (`reader.read(0, size)`); its environment here refuses
// any single read over `MAX_IMAGE_BYTES` (what one host call carries, so what `image_prepare` could take anyway), so a
// huge image file is an error result rather than hundreds of megabytes in the QuickJS heap.
import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import type { ToolExecutionApi, ToolRegistration } from "@earendil-works/pi-durable";
import { FileError, err, type BinaryReader, type ExecutionEnv } from "@earendil-works/pi-durable/env";
import { createEditTool, createReadTool, createWriteTool } from "@earendil-works/pi-durable/tools";
import { bool, obj, opt, str } from "@earendil-works/pi-schema";
import type { Context } from "@earendil-works/chord/context";
import type { Result } from "@earendil-works/pi-durable/env";
import { MAX_IMAGE_BYTES, hostImageProcessor } from "../../image-processor.ts";

/** `reader` whose reads of more than `MAX_IMAGE_BYTES` at once fail with `LimitExceeded` (text is read in 64 KiB chunks). */
function boundedReader(reader: BinaryReader, path: string): BinaryReader {
  const bounded = Object.create(reader) as BinaryReader;
  bounded.read = (offset, length, context) =>
    length > MAX_IMAGE_BYTES
      ? Promise.resolve(err(new FileError("invalid", `LimitExceeded: ${path} is ${length} bytes; images over ${MAX_IMAGE_BYTES} bytes cannot be read`, path)))
      : reader.read(offset, length, context);
  return bounded;
}

/** `env` whose binary readers are `boundedReader`s; everything else is `env`'s own. */
export function boundedEnv(env: ExecutionEnv): ExecutionEnv {
  const bounded = Object.create(env) as ExecutionEnv;
  bounded.openBinaryReader = async (path, options, context) => {
    const opened = await env.openBinaryReader(path, options, context);
    return opened.ok ? { ok: true, value: boundedReader(opened.value, path) } : opened;
  };
  return bounded;
}

/** Upstream `read` with the host image processor, over a `boundedEnv`. */
function imageRead(): ToolRegistration {
  const read = createReadTool({ images: hostImageProcessor }) as unknown as ToolRegistration;
  return {
    ...read,
    subject: args => ({ path: (args as { path: string }).path }),
    execute: (args, api, context) => read.execute(args, api.env ? { ...api, env: boundedEnv(api.env) } : api, context),
  };
}

/** An environment that moves without replacing (`VfsExecutionEnv`). */
type MoveEnv = ExecutionEnv & {
  moveFile(from: string, to: string, context: Context): Promise<Result<void, FileError>>;
};

/** The call's environment (as pi-durable's `requireEnv`, `dist/tools/env.js`). */
function requireEnv(api: ToolExecutionApi): ExecutionEnv {
  if (api.env === undefined) throw new Error("No execution environment is configured");
  return api.env;
}

/** The tool's result once `done` succeeds, or throws its error. */
function report(done: Result<void, FileError>, text: string) {
  if (!done.ok) throw done.error;
  return { output: [{ type: "text" as const, text }] };
}

const remove = defineTool({
  name: "delete_file",
  subject: ({ path }) => ({ path }),
  description:
    "Delete a file, or a folder and everything in it with recursive: true. This cannot be undone. A top-level folder such as /files cannot be deleted.",
  parameters: obj({
    path: str({ minLength: 1, description: "Path of the file or folder to delete (relative or absolute)" }),
    recursive: opt(bool({ description: "Set to true to delete a folder and everything in it" })),
  }),
  execute: async ({ path, recursive }, api, context) =>
    report(await requireEnv(api).remove(path, { recursive: recursive === true }, context), `Deleted ${path}`),
});

const move = defineTool({
  name: "move_file",
  subject: ({ from, to }) => ({ from, to }),
  description:
    "Move or rename a file or folder. Missing parent folders of the destination are created. It never overwrites: the call fails if the destination exists. Both paths must be in the same top-level folder (for example /files or /workspace); shared folders are not supported.",
  parameters: obj({
    from: str({ minLength: 1, description: "Path of the file or folder to move (relative or absolute)" }),
    to: str({ minLength: 1, description: "Its new path, including its name (not just the folder to put it in)" }),
  }),
  execute: async ({ from, to }, api, context) => {
    if (to.endsWith("/")) throw new Error(`${to}: give the destination's full path, including its name`);
    const env = requireEnv(api);
    if (!("moveFile" in env)) throw new Error("This environment cannot move files");
    return report(await (env as MoveEnv).moveFile(from, to, context), `Moved ${from} to ${to}`);
  },
});

export const FsTools = defineExtension({ name: "fs-tools", tools: [imageRead(), createWriteTool(), createEditTool(), remove, move] });
