/**
 * OPFSResourceLoader — Phase 4b ResourceLoader implementation.
 *
 * Reads skills, prompts, and agent files from a configurable OPFS root
 * (defaults to `/resources`). Themes and extensions return empty — themes
 * are TUI-specific and extensions need a sandboxed exec environment that
 * hasn't been built yet.
 *
 * TODO(phase-5): Load themes from `/resources/themes/` once we have a
 * mobile-compatible theme format.
 * TODO(phase-5): Load WASM-sandboxed extensions from `/resources/extensions/`.
 * TODO(phase-5): Use a proper YAML parser (e.g. yaml) for frontmatter once
 * usage grows beyond simple key: value pairs.
 */

import type {
  ResourceLoader,
  LoadExtensionsResult,
  Skill,
  PromptTemplate,
} from "@earendil-works/pi-coding-agent";
import { createExtensionRuntime, createSyntheticSourceInfo } from "@earendil-works/pi-coding-agent";

// Theme is an internal pi-coding-agent type not exposed from the package entry.
// Infer it from the ResourceLoader interface so we stay type-safe without an
// internal import that may break across package versions.
type ThemesResult = ReturnType<ResourceLoader["getThemes"]>;
import { existsSync, readFileSync, readdirSync } from "../stubs/node-fs";

// ResourceExtensionPaths is not re-exported from the main package entry.
// Extract it from the ResourceLoader interface directly.
type ResourceExtensionPaths = Parameters<ResourceLoader["extendResources"]>[0];

// TODO: handle CRLF line endings; currently \r\n files fall through as no-frontmatter.
const FRONTMATTER_RE = /^---\n([\s\S]*?)\n---\n?/;

/**
 * Parse YAML-like frontmatter from the start of a markdown file.
 * Only handles simple `key: value` pairs — no nesting, arrays, or quotes.
 * Returns the parsed metadata and the body text after the frontmatter block.
 */
function parseFrontmatter(text: string): { meta: Record<string, string>; body: string } {
  const m = text.match(FRONTMATTER_RE);
  if (!m) return { meta: {}, body: text };
  const meta: Record<string, string> = {};
  for (const line of m[1]!.split("\n")) {
    const idx = line.indexOf(":");
    if (idx === -1) continue;
    const k = line.slice(0, idx).trim();
    const v = line.slice(idx + 1).trim();
    if (k) meta[k] = v;
  }
  return { meta, body: text.slice(m[0]!.length) };
}

/**
 * OPFS-backed ResourceLoader. Reads bundled / user-installed skills, prompts,
 * and agents-files from a fixed OPFS root (defaults to `/resources`).
 *
 * All paths are OPFS virtual paths interpreted by `src/stubs/node-fs.ts` —
 * do NOT use Tauri `fs_bridge` here.
 *
 * Gracefully returns empty results for absent resource directories so the
 * agent starts cleanly even when the user has not installed any resources.
 */
export class OPFSResourceLoader implements ResourceLoader {
  constructor(private readonly root: string = "/resources") {}

  getExtensions(): LoadExtensionsResult {
    // TODO(phase-5): load WASM-sandboxed extensions from /resources/extensions/.
    return { extensions: [], errors: [], runtime: createExtensionRuntime() };
  }

  getSkills(): { skills: Skill[]; diagnostics: [] } {
    const dir = `${this.root}/skills`;
    if (!existsSync(dir)) return { skills: [], diagnostics: [] };

    const skills: Skill[] = [];
    for (const entry of readdirSync(dir)) {
      const skillPath = `${dir}/${entry}`;
      const skillFile = `${skillPath}/SKILL.md`;
      if (!existsSync(skillFile)) continue;
      const raw = readFileSync(skillFile, { encoding: "utf-8" }) as string;
      const { meta } = parseFrontmatter(raw);
      skills.push({
        name: meta["name"] ?? entry,
        description: meta["description"] ?? "",
        filePath: skillFile,
        baseDir: skillPath,
        sourceInfo: createSyntheticSourceInfo(skillPath, {
          source: "opfs-resource-loader",
          scope: "user",
          origin: "top-level",
          baseDir: skillPath,
        }),
        disableModelInvocation: meta["disable-model-invocation"] === "true",
      });
    }
    return { skills, diagnostics: [] };
  }

  getPrompts(): { prompts: PromptTemplate[]; diagnostics: [] } {
    const dir = `${this.root}/prompts`;
    if (!existsSync(dir)) return { prompts: [], diagnostics: [] };

    const prompts: PromptTemplate[] = [];
    for (const entry of readdirSync(dir)) {
      if (!entry.endsWith(".md")) continue;
      const filePath = `${dir}/${entry}`;
      const raw = readFileSync(filePath, { encoding: "utf-8" }) as string;
      const { meta, body } = parseFrontmatter(raw);
      prompts.push({
        name: meta["name"] ?? entry.replace(/\.md$/, ""),
        description: meta["description"] ?? "",
        argumentHint: meta["argumentHint"],
        content: body,
        sourceInfo: createSyntheticSourceInfo(filePath, {
          source: "opfs-resource-loader",
          scope: "user",
          origin: "top-level",
        }),
        filePath,
      });
    }
    return { prompts, diagnostics: [] };
  }

  getThemes(): ThemesResult {
    // TODO(phase-5): load themes from /resources/themes/ once we have a
    // mobile-compatible theme format.
    return { themes: [], diagnostics: [] };
  }

  getAgentsFiles(): { agentsFiles: Array<{ path: string; content: string }> } {
    const file = `${this.root}/AGENTS.md`;
    if (!existsSync(file)) return { agentsFiles: [] };
    const content = readFileSync(file, { encoding: "utf-8" }) as string;
    return { agentsFiles: [{ path: file, content }] };
  }

  getSystemPrompt(): string | undefined {
    return undefined;
  }

  getAppendSystemPrompt(): string[] {
    return [];
  }

  // eslint-disable-next-line @typescript-eslint/no-unused-vars
  extendResources(_paths: ResourceExtensionPaths): void {
    // No-op: OPFSResourceLoader reads directly from OPFS on each call.
    // Phase 5 can layer dynamic path extension on top if needed.
  }

  async reload(): Promise<void> {
    // No-op: loader is stateless; each getter reads from OPFS on demand.
  }
}
