import fs from "node:fs";

/**
 * Writes `bytes` (a string or Uint8Array) to `file` unless it already holds exactly those bytes, so an unchanged build
 * leaves the file's mtime alone. Cargo's `rerun-if-changed` on dist/ (core/pidroid-core/build.rs and
 * core/runtime/build.rs) then does not recompile the core after a build that changed nothing. Returns whether it wrote.
 */
export function writeIfChanged(file, bytes) {
  const data = typeof bytes === "string" ? Buffer.from(bytes, "utf8") : Buffer.from(bytes);
  try {
    if (fs.readFileSync(file).equals(data)) return false;
  } catch (e) {
    if (e.code !== "ENOENT") throw e;
  }
  fs.writeFileSync(file, data);
  return true;
}
