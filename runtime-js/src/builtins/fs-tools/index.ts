// The `fs-tools` extension: upstream `read`, `write` and `edit`, used as-is (spec §7.7). They work on the
// conversation's environment, which is `VfsExecutionEnv` (`HarnessOptions.env`); there is no `bash`.
//
// `read` gets the host-backed image processor (plan 1d Task 11, 1d-R25; pi-durable README "Tools":
// `createReadTool({ images })`), so it decodes, orients, converts and shrinks images instead of refusing large ones.
// Upstream's `read` then reads an image whole into the JS heap (`reader.read(0, size)`); its environment here refuses
// any single read over `MAX_IMAGE_BYTES` (what one host call carries, so what `image_prepare` could take anyway), so a
// huge image file is an error result rather than hundreds of megabytes in the QuickJS heap.
import { defineExtension } from "@earendil-works/pi-durable";
import type { ToolRegistration } from "@earendil-works/pi-durable";
import { FileError, err, type BinaryReader, type ExecutionEnv } from "@earendil-works/pi-durable/env";
import { createEditTool, createReadTool, createWriteTool } from "@earendil-works/pi-durable/tools";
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

export const FsTools = defineExtension({ name: "fs-tools", tools: [imageRead(), createWriteTool(), createEditTool()] });
