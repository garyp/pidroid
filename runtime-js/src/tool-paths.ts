// A port of `@earendil-works/pi-durable` 1.6.1 `dist/tools/path-utils.js` (`normalizeToolPath`, and `resolveToolPath`
// over the VFS environment's `absolutePath`), which the package does not export. Capability declarations resolve a
// tool's `path` argument exactly as the upstream `read`, `write` and `edit` tools do, so the approval card and the host
// call name the same path (spec §7.3 step 4). Keep it identical to upstream; `test/tool-paths.test.mjs` checks parity.
import { resolveVfsPath } from "./vfs-env.ts";

const UNICODE_SPACES = /[  -   　]/g;

export function normalizeToolPath(path: string): string {
  const normalized = path.replace(UNICODE_SPACES, " ");
  return normalized.startsWith("@") ? normalized.slice(1) : normalized;
}

/** The absolute VFS path a tool resolves `path` to in an environment at `cwd`. */
export function resolveToolPath(path: string, cwd: string): string {
  return resolveVfsPath(normalizeToolPath(path), cwd);
}
