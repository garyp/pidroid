// Skill discovery over Durable's `ExecutionEnv` (plan 2d Task 1): the directory walk of pi-coding-agent 1.8.0's
// `loadSkillsFromDirInternal` (`dist/core/skills.js` L125–207), reading through `listDir` / `readTextFile` instead of
// Node `fs` (QuickJS has none). A directory holding `SKILL.md` is a skill root and is not searched further; other
// directories are searched; names starting with `.` and `node_modules` are skipped.
//
// Differences from upstream, all listed in the plan's "Where PiDroid differs from Pi":
// - no root `.md` files as skills (upstream's `includeRootFiles`, L195–202): only `SKILL.md` directories;
// - no `.gitignore` / `.ignore` / `.fdignore` (L12, L37–56);
// - symlinks are not followed (L141–148, L171–183): the VFS has none;
// - at most `MAX_SKILL_DEPTH` directory levels below the root and `MAX_DISCOVERED_SKILLS` skills, which upstream does
//   not cap: they bound what an app-managed directory can cost on every request;
// - entries are read in name order, so the result (and "the first 200") does not depend on the file system's order.
import type { Context } from "@earendil-works/chord/context";
import type { ExecutionEnv, FileInfo } from "@earendil-works/pi-durable/env";
import { skillFromText, type Skill, type SkillDiagnostic } from "./format.ts";

/** Directory levels below the root that are searched for `SKILL.md` (the root is level 0). */
export const MAX_SKILL_DEPTH = 4;
/** Skills read from one root; the rest are not read. */
export const MAX_DISCOVERED_SKILLS = 200;

const byName = (a: FileInfo, b: FileInfo): number => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0);

/**
 * The skills under `root` and the diagnostics reading them gave. A missing or unreadable root, or directory, gives
 * nothing and no diagnostic (upstream's `catch {}`, L128–130, L205); an unreadable `SKILL.md` or a past-the-cap skill
 * gives a warning. `source` and `extension` fill each skill's `source` / `extension`; each skill's `dir` is its
 * directory relative to `root`.
 */
export async function discoverSkills(
  env: ExecutionEnv,
  root: string,
  context: Context,
  source: Skill["source"],
  extension?: string,
): Promise<{ skills: Skill[]; diagnostics: SkillDiagnostic[] }> {
  const skills: Skill[] = [];
  const diagnostics: SkillDiagnostic[] = [];
  const base = root.length > 1 && root.endsWith("/") ? root.slice(0, -1) : root;
  let capped = false;

  // `loadSkillsFromDirInternal`, L125–207.
  async function walk(dir: string, relDir: string, depth: number): Promise<void> {
    const listed = await env.listDir(dir, context);
    if (!listed.ok) return;
    const entries = [...listed.value].sort(byName);

    const manifest = entries.find(e => e.name === "SKILL.md" && e.kind === "file");
    if (manifest) {
      if (skills.length >= MAX_DISCOVERED_SKILLS) {
        if (!capped) {
          capped = true;
          diagnostics.push({ type: "warning", message: `Too many skills; only the first ${MAX_DISCOVERED_SKILLS} are read`, path: base });
        }
        return;
      }
      const filePath = dir === "/" ? "/SKILL.md" : `${dir}/SKILL.md`;
      const read = await env.readTextFile(filePath, context);
      if (!read.ok) {
        // L214–219.
        diagnostics.push({ type: "warning", message: read.error.message || "failed to read skill file", path: filePath });
        return;
      }
      const loaded = skillFromText(filePath, read.value, source, extension, relDir === "" ? undefined : relDir);
      if (loaded.skill) skills.push(loaded.skill);
      diagnostics.push(...loaded.diagnostics);
      return;
    }

    if (depth >= MAX_SKILL_DEPTH) return;
    for (const entry of entries) {
      if (capped) return;
      if (entry.name.startsWith(".") || entry.name === "node_modules") continue;
      if (entry.kind !== "directory") continue;
      await walk(dir === "/" ? `/${entry.name}` : `${dir}/${entry.name}`, relDir === "" ? entry.name : `${relDir}/${entry.name}`, depth + 1);
    }
  }

  await walk(base, "", 0);
  return { skills, diagnostics };
}
