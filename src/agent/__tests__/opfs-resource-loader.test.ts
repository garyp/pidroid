/**
 * Unit tests for OPFSResourceLoader.
 *
 * These run in vitest's Node environment where OPFS is not available.
 * We mock node-fs to provide an in-memory filesystem backed by a Map
 * so the loader logic can be tested without a real browser/worker environment.
 */
import { describe, expect, it, beforeEach, vi } from "vitest";

// ---------------------------------------------------------------------------
// In-memory filesystem mock — tracks dirs and file contents
// ---------------------------------------------------------------------------

// Shared in-memory store: path → string content (or null for directories)
const memFs = new Map<string, string | null>();

function resetMemFs(): void {
  memFs.clear();
}

function memMkdir(path: string): void {
  // Ensure all ancestors exist too
  const parts = path.replace(/^\/+/, "").split("/").filter(Boolean);
  for (let i = 1; i <= parts.length; i++) {
    const p = "/" + parts.slice(0, i).join("/");
    if (!memFs.has(p)) memFs.set(p, null); // null = directory
  }
}

function memWriteFile(path: string, content: string): void {
  // Ensure parent dir exists in shadow
  const parent = path.substring(0, path.lastIndexOf("/")) || "/";
  memMkdir(parent);
  memFs.set(path, content);
}

vi.mock("../../stubs/node-fs", () => ({
  existsSync: vi.fn((path: string) => memFs.has(path)),
  readFileSync: vi.fn((path: string, _opts?: unknown) => {
    const content = memFs.get(path);
    if (content === undefined || content === null) {
      throw new Error(`ENOENT: no such file or directory, open '${path}'`);
    }
    return content;
  }),
  readdirSync: vi.fn((path: string) => {
    if (!memFs.has(path)) {
      throw new Error(`ENOENT: no such file or directory, scandir '${path}'`);
    }
    const prefix = path.endsWith("/") ? path : path + "/";
    const children = new Set<string>();
    for (const key of memFs.keys()) {
      if (key.startsWith(prefix)) {
        const rest = key.slice(prefix.length);
        const firstSegment = rest.split("/")[0];
        if (firstSegment) children.add(firstSegment);
      }
    }
    return Array.from(children);
  }),
  mkdirSync: vi.fn((path: string, _opts?: unknown) => memMkdir(path)),
  writeFileSync: vi.fn((path: string, content: string) => memWriteFile(path, content)),
  primeSyncHandle: vi.fn().mockResolvedValue(undefined),
  initOPFSStub: vi.fn(),
}));

// Import under test AFTER mock is established
import { OPFSResourceLoader } from "../opfs-resource-loader";

describe("OPFSResourceLoader", () => {
  beforeEach(() => {
    resetMemFs();
  });

  it("returns empty results when no resources are present", () => {
    const loader = new OPFSResourceLoader("/resources");
    expect(loader.getSkills().skills).toEqual([]);
    expect(loader.getPrompts().prompts).toEqual([]);
    expect(loader.getThemes().themes).toEqual([]);
    expect(loader.getAgentsFiles().agentsFiles).toEqual([]);
    const ext = loader.getExtensions();
    expect(ext.extensions).toEqual([]);
    expect(ext.errors).toEqual([]);
    expect(ext.runtime).toBeDefined();
  });

  it("loads markdown prompt templates with frontmatter", () => {
    memMkdir("/resources/prompts");
    memWriteFile(
      "/resources/prompts/hello.md",
      "---\nname: hello\ndescription: greets\n---\n\nHello world",
    );
    const loader = new OPFSResourceLoader("/resources");
    const { prompts } = loader.getPrompts();
    expect(prompts).toHaveLength(1);
    expect(prompts[0]!.name).toBe("hello");
    expect(prompts[0]!.description).toBe("greets");
    expect(prompts[0]!.content).toContain("Hello world");
    expect(prompts[0]!.filePath).toBe("/resources/prompts/hello.md");
    // sourceInfo should be a valid SourceInfo (has path, source, scope, origin)
    expect(prompts[0]!.sourceInfo.path).toBe("/resources/prompts/hello.md");
    expect(prompts[0]!.sourceInfo.scope).toBe("user");
  });

  it("loads AGENTS.md as an agent file", () => {
    memMkdir("/resources");
    memWriteFile("/resources/AGENTS.md", "# Agent guidance\n");
    const loader = new OPFSResourceLoader("/resources");
    const { agentsFiles } = loader.getAgentsFiles();
    expect(agentsFiles).toHaveLength(1);
    expect(agentsFiles[0]!.content).toContain("Agent guidance");
    expect(agentsFiles[0]!.path).toBe("/resources/AGENTS.md");
  });

  it("extensions stays empty (Phase 5 territory)", () => {
    const loader = new OPFSResourceLoader("/resources");
    const result = loader.getExtensions();
    expect(result.extensions).toEqual([]);
    expect(result.errors).toEqual([]);
    expect(result.runtime).toBeDefined();
  });

  it("loads skills from subdirectories with SKILL.md", () => {
    memWriteFile(
      "/resources/skills/my-skill/SKILL.md",
      "---\nname: my-skill\ndescription: does things\n---\n\nSkill body",
    );
    memWriteFile(
      "/resources/skills/another/SKILL.md",
      "---\nname: another\ndescription: more things\ndisable-model-invocation: true\n---\n\nAnother body",
    );
    const loader = new OPFSResourceLoader("/resources");
    const { skills } = loader.getSkills();
    expect(skills).toHaveLength(2);
    const names = skills.map((s) => s.name).sort();
    expect(names).toEqual(["another", "my-skill"]);
    const another = skills.find((s) => s.name === "another");
    expect(another?.disableModelInvocation).toBe(true);
  });

});
