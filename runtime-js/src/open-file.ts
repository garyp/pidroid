// A file open for reading and writing at an offset, over any `ExecutionEnv`: what `envFs`'s `FileHandle` stands on.
// PiDroid's own environment has `openFile`. Pi Durable's interface has a reader at an offset, but for writing only whole
// files, additions and cuts, so over another environment (a test's) a file is written at its end only.
import type { Context } from "@earendil-works/chord/context";
import { FileError, err, ok, type ExecutionEnv, type FileInfo, type Result } from "@earendil-works/pi-durable/env";
import type { OpenFlag, VfsExecutionEnv, VfsFile } from "./vfs-env.ts";

/** What an open file does. `read` and `write` take any length; `read` may give fewer bytes, and none at the end. */
export type OpenFile = Pick<VfsFile, "info" | "read" | "write" | "close" | "staged">;

export function openFile(env: ExecutionEnv & Partial<Pick<VfsExecutionEnv, "openFile">>, path: string, flag: OpenFlag, context: Context): Promise<Result<OpenFile, FileError>> {
  return env.openFile ? env.openFile(path, flag, context) : openAtEnd(env, path, flag, context);
}

async function openAtEnd(env: ExecutionEnv, path: string, flag: OpenFlag, context: Context): Promise<Result<OpenFile, FileError>> {
  const found: Result<FileInfo, FileError> = await env.fileInfo(path, context);
  if (found.ok && found.value.kind === "directory") return err(new FileError("is_directory", `${path}: is a directory`, path));
  if (found.ok && flag === "wx") return err(new FileError("invalid", `${path}: already exists`, path));
  if (!found.ok && (found.error.code !== "not_found" || flag === "r" || flag === "r+")) return found;
  if (!found.ok || flag === "w") {
    const made = await env.writeFile(path, new Uint8Array(0), context);
    if (!made.ok) return made;
  }
  let size = found.ok && flag !== "w" ? found.value.size : 0;
  return ok({
    staged: false,
    info: context => env.fileInfo(path, context),
    async read(offset, length, context) {
      const reader = await env.openBinaryReader(path, undefined, context);
      if (!reader.ok) return reader;
      try {
        return await reader.value.read(offset, length, context);
      } finally {
        await reader.value.close(context);
      }
    },
    async write(offset, data, context) {
      if (flag !== "a" && offset !== size) return err(new FileError("not_supported", `${path}: this file system writes only at the end of a file`, path));
      const done = await env.appendFile(path, data, context);
      if (done.ok) size += data.length;
      return done;
    },
    close: async () => ok(undefined),
  });
}
