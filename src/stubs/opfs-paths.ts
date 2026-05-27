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
export const PATH_MIGRATION_MARKER = `${PI_ROOT}/.pidroid-migration-v1`;

export function extensionBundlePath(name: string): string {
  return `${PATH_EXTENSIONS_DIR}/${name}.js`;
}

// Old paths from before this migration. Used by opfs-path-migration.ts to
// move existing data to the new locations. After all installs in the wild
// have been migrated, these entries can be deleted.
export const OLD_TO_NEW_PATHS: ReadonlyArray<readonly [string, string]> = [
  ["/models.json", PATH_MODELS_JSON],
  ["/settings/global.json", PATH_SETTINGS_GLOBAL],
  ["/settings/project.json", PATH_SETTINGS_PROJECT],
  ["/extensions/.approvals.json", PATH_APPROVALS_JSON],
  // resources/extensions/*.js are listed individually; they're known bundles.
  ["/resources/extensions/mobile-defaults.js", extensionBundlePath("mobile-defaults")],
  ["/resources/extensions/undo-redo.js", extensionBundlePath("undo-redo")],
  ["/resources/extensions/todo.js", extensionBundlePath("todo")],
  ["/resources/extensions/web-fetch.js", extensionBundlePath("web-fetch")],
  ["/resources/extensions/session-share.js", extensionBundlePath("session-share")],
];
