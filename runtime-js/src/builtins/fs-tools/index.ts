// The `fs-tools` extension: upstream `read`, `write` and `edit` (spec §7.7), with PiDroid's limits and messages, and PiDroid's `delete` and
// `move`. They work on the conversation's environment, which is `VfsExecutionEnv` (`HarnessOptions.env`); there is no
// `bash`.
//
// Why `delete` and `move` are our own: neither pi-durable 1.12.0 (`dist/tools/`) nor pi-coding-agent 1.12.0
// (`dist/core/tools/`) ships one. `delete` is `ExecutionEnv.remove`; `move` is `VfsExecutionEnv.moveFile`, because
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
import { MAX_IMAGE_BYTES, imageProcessor } from "pidroid:images";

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

/**
 * `read`'s advice for a line past its byte limit suggests a shell command, and there is no `bash` here. pi-durable
 * 1.12.0 `dist/tools/read.js` has no column offset either, so the sentence says what can be done instead.
 */
const BASH_ADVICE = / Use bash: .*$/s;
const LONG_LINE_ADVICE = " The rest of the line cannot be read; grep shows the part around a match.";

/** Upstream `read` with PiDroid's image processor, over a `boundedEnv`, and its own advice for a long line. */
function imageRead(): ToolRegistration {
  const read = createReadTool({ images: imageProcessor }) as unknown as ToolRegistration;
  return {
    ...read,
    subject: args => ({ path: (args as { path: string }).path }),
    execute: async (args, api, context) => {
      const result = await read.execute(args, api.env ? { ...api, env: boundedEnv(api.env) } : api, context);
      // A result has diagnostics; a parked call does not.
      if (!("diagnostics" in result) || result.diagnostics === undefined) return result;
      return { ...result, diagnostics: result.diagnostics.map(d => ({ ...d, message: d.message.replace(BASH_ADVICE, LONG_LINE_ADVICE) })) };
    },
  };
}

/**
 * `env` whose `writeFile` throws a plain sentence when storage is full. `edit` words a failed write by its code alone, so
 * the error is thrown, not returned. A write that finds storage full is told by its message's ending (`extensions.md`).
 */
function saysWhenFull(env: ExecutionEnv): ExecutionEnv {
  const on = Object.create(env) as ExecutionEnv;
  on.writeFile = async (path, content, context) => {
    const done = await env.writeFile(path, content, context);
    if (done.ok || done.error.code !== "unknown" || !done.error.message.endsWith("your phone's storage is full")) return done;
    // A file in /shared that may be damaged: the message says where its new content is.
    const damaged = done.error.message.includes(": it may be damaged,") ? ` ${done.error.message}` : "";
    throw new Error(`Your phone's storage is full. ${path} could not be written.${damaged}`);
  };
  return on;
}

/** Upstream `write`, over `saysWhenFull`. */
function plainWrite(): ToolRegistration {
  const write = createWriteTool() as unknown as ToolRegistration;
  return { ...write, execute: (args, api, context) => write.execute(args, api.env ? { ...api, env: saysWhenFull(api.env) } : api, context) };
}

/** Largest file `edit` changes: it holds the file's text several times over, whole and in lines, to change and compare it. */
const MAX_EDIT = 32 << 20;

/** Upstream `edit`, which refuses a file that would not leave it room for its work. */
function boundedEdit(): ToolRegistration {
  const edit = createEditTool() as unknown as ToolRegistration;
  const bounded = (env: ExecutionEnv): ExecutionEnv => {
    const on = saysWhenFull(env);
    on.readTextFile = async (path, context) => {
      const info = await env.fileInfo(path, context);
      if (info.ok && info.value.size > MAX_EDIT) throw new Error(`${path} is ${Math.ceil(info.value.size / 1e6)} MB. PiDroid can edit files up to ${MAX_EDIT >> 20} MB.`);
      return env.readTextFile(path, context);
    };
    return on;
  };
  return { ...edit, execute: (args, api, context) => edit.execute(args, api.env ? { ...api, env: bounded(api.env) } : api, context) };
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
  name: "delete",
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
  name: "move",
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

export const FsTools = defineExtension({ name: "fs-tools", tools: [imageRead(), plainWrite(), boundedEdit(), remove, move] });
