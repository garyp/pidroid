/**
 * Tests for Phase 5 T7: multi-file skill loading, frontmatter validation,
 * and prompt argument substitution wiring in OPFSResourceLoader.
 */
import { describe, expect, it, beforeEach, vi } from "vitest";

// ---------------------------------------------------------------------------
// In-memory filesystem mock — same pattern as opfs-resource-loader.test.ts
// ---------------------------------------------------------------------------

const memFs = new Map<string, string | null>();

function resetMemFs(): void {
  memFs.clear();
}

function memMkdir(path: string): void {
  const parts = path.replace(/^\/+/, "").split("/").filter(Boolean);
  for (let i = 1; i <= parts.length; i++) {
    const p = "/" + parts.slice(0, i).join("/");
    if (!memFs.has(p)) memFs.set(p, null);
  }
}

function memWriteFile(path: string, content: string): void {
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

import { OPFSResourceLoader } from "../opfs-resource-loader";

// ---------------------------------------------------------------------------
// Subtask B: Frontmatter validation — skills
// ---------------------------------------------------------------------------

describe("OPFSResourceLoader skill frontmatter validation", () => {
  beforeEach(() => resetMemFs());

  it("uses directory name as fallback when name is absent from frontmatter", () => {
    memWriteFile("/res/skills/my-skill/SKILL.md", "Just body text, no frontmatter");
    const loader = new OPFSResourceLoader("/res");
    const { skills, diagnostics } = loader.getSkills();
    expect(skills).toHaveLength(1);
    expect(skills[0]!.name).toBe("my-skill");
    // No error diagnostic — directory name is a valid fallback.
    expect(diagnostics.filter((d) => d.type === "error")).toHaveLength(0);
  });

  it("emits warning diagnostic when description is missing", () => {
    memWriteFile("/res/skills/nodesc/SKILL.md", "---\nname: nodesc\n---\nBody");
    const loader = new OPFSResourceLoader("/res");
    const { skills, diagnostics } = loader.getSkills();
    expect(skills).toHaveLength(1);
    expect(diagnostics).toHaveLength(1);
    expect(diagnostics[0]!.type).toBe("warning");
    expect(diagnostics[0]!.message).toContain("nodesc");
    expect(diagnostics[0]!.path).toContain("SKILL.md");
  });

  it("emits error and skips skill when name contains a slash", () => {
    memWriteFile(
      "/res/skills/bad-slash/SKILL.md",
      "---\nname: foo/bar\ndescription: bad\n---\nBody",
    );
    const loader = new OPFSResourceLoader("/res");
    const { skills, diagnostics } = loader.getSkills();
    expect(skills).toHaveLength(0);
    expect(diagnostics).toHaveLength(1);
    expect(diagnostics[0]!.type).toBe("error");
    expect(diagnostics[0]!.message).toContain("foo/bar");
    expect(diagnostics[0]!.path).toContain("SKILL.md");
  });

  it("emits error and skips skill when name contains whitespace", () => {
    memWriteFile(
      "/res/skills/bad-space/SKILL.md",
      "---\nname: foo bar\ndescription: bad\n---\nBody",
    );
    const loader = new OPFSResourceLoader("/res");
    const { skills, diagnostics } = loader.getSkills();
    expect(skills).toHaveLength(0);
    expect(diagnostics).toHaveLength(1);
    expect(diagnostics[0]!.type).toBe("error");
    expect(diagnostics[0]!.message).toContain("foo bar");
  });

  it("loads valid skills and collects diagnostics without crashing", () => {
    memWriteFile(
      "/res/skills/good/SKILL.md",
      "---\nname: good\ndescription: A fine skill\n---\nBody",
    );
    memWriteFile(
      "/res/skills/bad/SKILL.md",
      "---\nname: bad name\ndescription: has whitespace\n---\nBody",
    );
    const loader = new OPFSResourceLoader("/res");
    const { skills, diagnostics } = loader.getSkills();
    expect(skills).toHaveLength(1);
    expect(skills[0]!.name).toBe("good");
    expect(diagnostics).toHaveLength(1);
    expect(diagnostics[0]!.type).toBe("error");
  });

  it("emits error diagnostic when SKILL.md cannot be read", () => {
    // Directory exists but file does not — existsSync returns true for dir,
    // but readFileSync will throw for the file path.
    // Simulate: directory present, SKILL.md claimed present (existsSync mocked
    // to return true for dir entry) but read throws.
    memMkdir("/res/skills/unreadable");
    // Register the SKILL.md path in the shadow so existsSync returns true,
    // but leave content as null (directory sentinel) so readFileSync throws.
    memFs.set("/res/skills/unreadable/SKILL.md", null);
    const loader = new OPFSResourceLoader("/res");
    const { skills, diagnostics } = loader.getSkills();
    expect(skills).toHaveLength(0);
    expect(diagnostics).toHaveLength(1);
    expect(diagnostics[0]!.type).toBe("error");
    expect(diagnostics[0]!.message).toContain("Failed to read");
  });
});

// ---------------------------------------------------------------------------
// Subtask A: Multi-file skills — baseDir set correctly
// ---------------------------------------------------------------------------

describe("OPFSResourceLoader multi-file skill loading", () => {
  beforeEach(() => resetMemFs());

  it("sets baseDir to the skill directory, not the SKILL.md path", () => {
    memWriteFile(
      "/res/skills/multi/SKILL.md",
      "---\nname: multi\ndescription: has sub-files\n---\nBody",
    );
    // Sub-files: scripts/helper.sh and reference/notes.md
    memWriteFile("/res/skills/multi/scripts/helper.sh", "#!/bin/sh\necho hello");
    memWriteFile("/res/skills/multi/reference/notes.md", "# Notes");
    const loader = new OPFSResourceLoader("/res");
    const { skills } = loader.getSkills();
    expect(skills).toHaveLength(1);
    expect(skills[0]!.filePath).toBe("/res/skills/multi/SKILL.md");
    expect(skills[0]!.baseDir).toBe("/res/skills/multi");
  });

  it("skill directory with non-.md sub-files still loads correctly", () => {
    memWriteFile(
      "/res/skills/scripted/SKILL.md",
      "---\nname: scripted\ndescription: uses scripts\n---\nBody",
    );
    memWriteFile("/res/skills/scripted/run.sh", "#!/bin/sh");
    memWriteFile("/res/skills/scripted/config.json", '{"key":"value"}');
    const loader = new OPFSResourceLoader("/res");
    const { skills, diagnostics } = loader.getSkills();
    expect(skills).toHaveLength(1);
    expect(skills[0]!.name).toBe("scripted");
    expect(diagnostics.filter((d) => d.type === "error")).toHaveLength(0);
  });
});

// ---------------------------------------------------------------------------
// Subtask C: Prompt content kept raw (substitution at invocation time)
// ---------------------------------------------------------------------------

describe("OPFSResourceLoader prompt raw template content", () => {
  beforeEach(() => resetMemFs());

  it("preserves $1 placeholder verbatim in prompt content", () => {
    memWriteFile(
      "/res/prompts/greet.md",
      "---\nname: greet\ndescription: greet someone\nargumentHint: name\n---\nHello $1!",
    );
    const loader = new OPFSResourceLoader("/res");
    const { prompts } = loader.getPrompts();
    expect(prompts).toHaveLength(1);
    expect(prompts[0]!.content).toBe("Hello $1!");
    expect(prompts[0]!.argumentHint).toBe("name");
  });

  it("preserves $@ placeholder verbatim in prompt content", () => {
    memWriteFile(
      "/res/prompts/summarize.md",
      "---\nname: summarize\ndescription: summarize\n---\nSummarize: $@",
    );
    const loader = new OPFSResourceLoader("/res");
    const { prompts } = loader.getPrompts();
    expect(prompts[0]!.content).toBe("Summarize: $@");
  });

  it("preserves {{args}} placeholder verbatim in prompt content", () => {
    memWriteFile(
      "/res/prompts/legacy.md",
      "---\nname: legacy\ndescription: uses curly-brace style\n---\nDo: {{args}}",
    );
    const loader = new OPFSResourceLoader("/res");
    const { prompts } = loader.getPrompts();
    expect(prompts[0]!.content).toBe("Do: {{args}}");
  });

  it("getPrompts returns ResourceDiagnostic[] (not literal [])", () => {
    const loader = new OPFSResourceLoader("/res");
    const { diagnostics } = loader.getPrompts();
    expect(Array.isArray(diagnostics)).toBe(true);
  });
});

// ---------------------------------------------------------------------------
// Subtask C: substituteArgs re-export is importable
// ---------------------------------------------------------------------------

describe("prompt-args substituteArgs re-export", () => {
  it("substituteArgs substitutes $1 placeholder", async () => {
    // Dynamic import to avoid top-level import of the deep subpath (which
    // vitest in Node env would try to resolve differently). We just verify
    // the module can be imported and the function works.
    const { substituteArgs } = await import("../prompt-args");
    expect(substituteArgs("Hello $1!", ["world"])).toBe("Hello world!");
  });

  it("substituteArgs substitutes $@ with all args", async () => {
    const { substituteArgs } = await import("../prompt-args");
    expect(substituteArgs("Args: $@", ["a", "b", "c"])).toBe("Args: a b c");
  });

  it("parseCommandArgs parses quoted strings", async () => {
    const { parseCommandArgs } = await import("../prompt-args");
    expect(parseCommandArgs('hello "world foo" bar')).toEqual(["hello", "world foo", "bar"]);
  });
});
