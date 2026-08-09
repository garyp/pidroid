import { describe, it, expect } from "vitest";
import { join } from "node:path";

// A Tauri v2 plugin command only works if the SAME command name appears in
// THREE places, and Tauri enforces them independently:
//
//   1. `src/lib.rs`  — the `#[tauri::command]` fn is listed in
//      `tauri::generate_handler![...]` (command registration).
//   2. `build.rs`    — the name is in `const COMMANDS: &[&str]`, which
//      `tauri_plugin::Builder` turns into the per-command ACL permission files.
//   3. `permissions/default.toml` — `allow-<kebab-name>` is in the `[default]`
//      set, which `src-tauri/capabilities/*.json` grants as `<plugin>:default`.
//
// Miss #2 and the command is rejected at invoke time with the maddening
// "<plugin>.<cmd> not allowed. Command not found" — even though the Rust fn
// exists and compiles. Miss #3 and it's rejected the same way once #2 is fixed.
// Both have bitten this repo (force_resume/force_restart, then
// sweep_orphaned_files). Nothing at compile time catches the drift, so this test
// does — it fails loudly the moment a new command is added to one place but not
// the others, instead of surfacing only on-device.
//
// Scans as text via native fs, mirroring tests/android-versions-consistency.test.ts
// and tests/no-pi-ai-compat-import.test.ts (see those for why not execSync/grep).
declare const require: (id: string) => unknown;
const nativeFs = require("fs") as typeof import("fs");

const repoRoot = new URL("..", import.meta.url).pathname;
const read = (rel: string) => nativeFs.readFileSync(join(repoRoot, rel), "utf8");
const exists = (rel: string) => nativeFs.existsSync(join(repoRoot, rel));

const PLUGINS_DIR = "src-tauri/plugins";

/** Plugin dirs (repo-relative) that own a `build.rs` with a `COMMANDS` list. */
function pluginDirs(): string[] {
  const dirs: string[] = [];
  for (const name of nativeFs.readdirSync(join(repoRoot, PLUGINS_DIR))) {
    const rel = `${PLUGINS_DIR}/${name}`;
    if (exists(`${rel}/build.rs`) && exists(`${rel}/src/lib.rs`) && read(`${rel}/build.rs`).includes("COMMANDS")) {
      dirs.push(rel);
    }
  }
  return dirs;
}

/** The quoted command names inside `const COMMANDS: &[&str] = &[ ... ];`. */
function buildRsCommands(pluginDir: string): string[] {
  const src = read(`${pluginDir}/build.rs`);
  const block = /const\s+COMMANDS\s*:\s*&\[&str\]\s*=\s*&\[([\s\S]*?)\]\s*;/.exec(src);
  if (!block) throw new Error(`${pluginDir}/build.rs: no \`const COMMANDS: &[&str] = &[...]\` found`);
  return [...block[1]!.matchAll(/"([a-z0-9_]+)"/g)].map((m) => m[1]!);
}

/** The command idents inside `tauri::generate_handler![ ... ]` in lib.rs. */
function generateHandlerCommands(pluginDir: string): string[] {
  const src = read(`${pluginDir}/src/lib.rs`);
  const block = /generate_handler!\s*\[([\s\S]*?)\]/.exec(src);
  if (!block) throw new Error(`${pluginDir}/src/lib.rs: no \`generate_handler![...]\` found`);
  return [...block[1]!.matchAll(/\b([a-z0-9_]+)\b/g)].map((m) => m[1]!);
}

/** The `allow-...` identifiers in `permissions/default.toml`'s `[default]` set. */
function defaultPermissions(pluginDir: string): string[] {
  const rel = `${pluginDir}/permissions/default.toml`;
  if (!exists(rel)) return [];
  const src = read(rel);
  const block = /\[default\][\s\S]*?permissions\s*=\s*\[([\s\S]*?)\]/.exec(src);
  if (!block) return [];
  return [...block[1]!.matchAll(/"(allow-[a-z0-9-]+)"/g)].map((m) => m[1]!);
}

const kebab = (cmd: string) => cmd.replace(/_/g, "-");

describe("tauri plugin command consistency", () => {
  const dirs = pluginDirs();

  it("finds at least one plugin to check (guards the scan itself)", () => {
    expect(dirs.length).toBeGreaterThan(0);
  });

  describe.each(dirs)("%s", (pluginDir) => {
    const handler = new Set(generateHandlerCommands(pluginDir));
    const commands = new Set(buildRsCommands(pluginDir));

    it("build.rs COMMANDS matches lib.rs generate_handler! (both directions)", () => {
      const missingFromBuildRs = [...handler].filter((c) => !commands.has(c));
      const missingFromHandler = [...commands].filter((c) => !handler.has(c));
      expect(
        missingFromBuildRs,
        `commands registered in generate_handler! but absent from build.rs COMMANDS ` +
          `(these are rejected on-device as "not allowed. Command not found"): ${missingFromBuildRs.join(", ")}`,
      ).toEqual([]);
      expect(
        missingFromHandler,
        `names in build.rs COMMANDS with no matching generate_handler! command: ${missingFromHandler.join(", ")}`,
      ).toEqual([]);
    });

    it("every command has an allow-<name> in permissions/default.toml", () => {
      // Only assert when the plugin ships a default.toml (all current ones do);
      // a plugin could legitimately grant permissions via a non-default set.
      if (!exists(`${pluginDir}/permissions/default.toml`)) return;
      const allowed = new Set(defaultPermissions(pluginDir));
      const missing = [...handler].filter((c) => !allowed.has(`allow-${kebab(c)}`));
      expect(
        missing,
        `commands with no "allow-<name>" in default.toml's [default] set ` +
          `(rejected on-device once build.rs is fixed): ${missing.map((c) => `allow-${kebab(c)}`).join(", ")}`,
      ).toEqual([]);
    });
  });
});
