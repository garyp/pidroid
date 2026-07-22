// src/stubs/opfs-paths.ts
//
// Canonical OPFS paths for PiDroid-managed state. All live under
// /home/user/.pi/ so that Plan B can mount OPFS at that single prefix.
//
// The OPFS mount in Plan B will serve everything under /home/user/.pi/;
// pi-coding-agent's own session paths (/home/user/.pi/agent/sessions/...)
// are already under this prefix.

export const PI_ROOT = "/home/user/.pi";

export const PATH_MODELS_JSON = `${PI_ROOT}/models.json`;
export const PATH_SETTINGS_GLOBAL = `${PI_ROOT}/settings/global.json`;
export const PATH_SETTINGS_PROJECT = `${PI_ROOT}/settings/project.json`;
export const PATH_APPROVALS_JSON = `${PI_ROOT}/extensions/.approvals.json`;
export const PATH_RESOURCES_DIR = `${PI_ROOT}/resources`;
export const PATH_EXTENSIONS_DIR = `${PATH_RESOURCES_DIR}/extensions`;

export function extensionBundlePath(name: string): string {
  return `${PATH_EXTENSIONS_DIR}/${name}.js`;
}

/**
 * Convert an absolute OPFS path ("/a/b/c") to path-parts (["a", "b", "c"]) for
 * primeSyncHandle / the OPFS sync-handle pool. Leading slashes and empty
 * segments are dropped. Canonical home for what used to be duplicated as a
 * local helper in worker.ts / opfs-resource-loader.ts and inline in
 * pi-rpc-server.ts.
 */
export function pathParts(path: string): string[] {
  return path.replace(/^\/+/, "").split("/").filter(Boolean);
}
