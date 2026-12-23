// How a tool's `path` argument becomes an absolute VFS path, exactly as pi-durable's `read`, `write` and `edit` tools
// resolve it, so a capability declaration (the approval card) names the path the tool uses (spec §7.3 step 4). The
// resolution is pi-durable's own `dist/tools/path-utils.js`, which the package does not export, imported by path:
// - `write` takes the path as written;
// - `read` and `edit` take the first of its spellings that names a file (Unicode spaces, NFD accents, curly
//   apostrophes), looked up with `env.exists`, else the path as written.
// PiDroid's other tools take their paths as written (`toolPath`). `test/tool-paths.test.mjs` checks parity.
export { resolveReadToolPath, resolveWriteToolPath } from "../node_modules/@earendil-works/pi-durable/dist/tools/path-utils.js";
import { resolveVfsPath } from "./vfs-env.ts";

/**
 * The absolute VFS path `path`, as written, names in a `VfsExecutionEnv` at `cwd`: what `resolveWriteToolPath`
 * answers there, for declarations that cannot wait for it.
 */
export function toolPath(path: string, cwd: string): string {
  return resolveVfsPath(path, cwd);
}
