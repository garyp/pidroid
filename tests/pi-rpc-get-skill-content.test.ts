/**
 * Phase 5 / T4: unit tests for the `get_skill_content` RPC handler.
 *
 * Verifies that the handler:
 * - Returns the raw template body (frontmatter stripped) when the skill exists.
 * - Returns an RPC error when the skill is not found.
 * - Returns an RPC error when readFileSync throws.
 * - Returns an RPC error when no resource loader is configured.
 */
import { beforeEach, describe, expect, it, vi } from "vitest";
import { createPiRpcServer } from "../src/agent/pi-rpc-server";
import type { SkillContentResult } from "../src/pi-rpc/types";
import { createInMemoryChannel } from "./helpers/in-memory-channel";
import { PiRpcClient } from "../src/pi-rpc/client";

// ---------------------------------------------------------------------------
// node-fs stub mock — controls what readFileSync returns per test
// ---------------------------------------------------------------------------
const mockReadFileSync = vi.fn();
vi.mock("../src/stubs/node-fs", () => ({
  existsSync: vi.fn().mockReturnValue(false),
  statSync: vi.fn(),
  unlinkSync: vi.fn(),
  readFileSync: (...args: unknown[]) => mockReadFileSync(...args),
  primeSyncHandle: vi.fn().mockResolvedValue(undefined),
  drainWriteBuffer: vi.fn().mockResolvedValue(undefined),
  initOPFSStub: vi.fn(),
}));

// ---------------------------------------------------------------------------
// @tauri-apps/api/core mock
// ---------------------------------------------------------------------------
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockResolvedValue(undefined),
}));

// ---------------------------------------------------------------------------
// Helpers (reused from pi-rpc-get-commands test pattern)
// ---------------------------------------------------------------------------

function makeSkill(name: string, filePath: string, disableModelInvocation = false) {
  return {
    name,
    description: `Description for ${name}`,
    filePath,
    baseDir: `/resources/skills/${name}`,
    sourceInfo: {},
    disableModelInvocation,
  } as any;
}

function makeFakeSession() {
  return {
    sessionFile: "/sessions/test.jsonl",
    sessionId: "sess-001",
    messages: [],
    sessionManager: { getLeafId: vi.fn().mockReturnValue("entry-1"), getSessionDir: vi.fn() },
    subscribe: vi.fn().mockReturnValue(() => {}),
    prompt: vi.fn().mockResolvedValue(undefined),
    abort: vi.fn().mockResolvedValue(undefined),
    setModel: vi.fn().mockResolvedValue(undefined),
    setSessionName: vi.fn(),
    compact: vi.fn().mockResolvedValue({ summary: "compacted" }),
    setAutoCompactionEnabled: vi.fn(),
    steer: vi.fn().mockResolvedValue(undefined),
    followUp: vi.fn().mockResolvedValue(undefined),
    clearQueue: vi.fn(),
    setSteeringMode: vi.fn(),
    setFollowUpMode: vi.fn(),
    setAutoRetryEnabled: vi.fn(),
    abortRetry: vi.fn(),
    cycleModel: vi.fn().mockResolvedValue(undefined),
    setThinkingLevel: vi.fn(),
    cycleThinkingLevel: vi.fn(),
    getSessionStats: vi.fn().mockReturnValue({}),
    exportToJsonl: vi.fn(),
    exportToHtml: vi.fn().mockResolvedValue(""),
    modelRegistry: { getAvailable: vi.fn().mockReturnValue([]) },
    settingsManager: {
      getDefaultModel: vi.fn(),
      getDefaultProvider: vi.fn(),
      getDefaultThinkingLevel: vi.fn(),
      getCompactionEnabled: vi.fn(),
      getRetryEnabled: vi.fn(),
    },
    extensionRunner: {
      onError: vi.fn().mockReturnValue(() => {}),
      getRegisteredCommands: vi.fn().mockReturnValue([]),
    },
  } as any;
}

function makeFakeRuntime(session: ReturnType<typeof makeFakeSession>) {
  return {
    session,
    cwd: "/project",
    setRebindSession: vi.fn(),
    newSession: vi.fn().mockResolvedValue({ cancelled: false }),
    switchSession: vi.fn().mockResolvedValue({ cancelled: false }),
    fork: vi.fn().mockResolvedValue({ cancelled: false }),
  } as any;
}

function makeResourceLoader(skills: ReturnType<typeof makeSkill>[]) {
  return {
    getSkills: vi.fn().mockReturnValue({ skills, diagnostics: [] }),
    getExtensions: vi.fn().mockReturnValue({ extensions: [], errors: [], runtime: {} }),
    getPrompts: vi.fn().mockReturnValue({ prompts: [], diagnostics: [] }),
    getThemes: vi.fn().mockReturnValue({ themes: [], diagnostics: [] }),
    getAgentsFiles: vi.fn().mockReturnValue({ agentsFiles: [] }),
    getSystemPrompt: vi.fn().mockReturnValue(undefined),
    getAppendSystemPrompt: vi.fn().mockReturnValue([]),
    extendResources: vi.fn(),
    reload: vi.fn().mockResolvedValue(undefined),
  } as any;
}

function setup(skills: ReturnType<typeof makeSkill>[]) {
  const { port1, port2 } = createInMemoryChannel();
  const session = makeFakeSession();
  const runtime = makeFakeRuntime(session);
  const resourceLoader = makeResourceLoader(skills);
  createPiRpcServer({ port: port2 as any, runtime, resourceLoader });
  const client = new PiRpcClient(port1 as any);
  return { client };
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

describe("get_skill_content RPC handler — caching", () => {
  beforeEach(() => {
    mockReadFileSync.mockReset();
  });
  it("calls readFileSync only once for two consecutive requests for the same skill", async () => {
    const { client } = setup([
      makeSkill("cached-skill", "/resources/skills/cached-skill/SKILL.md"),
    ]);
    mockReadFileSync.mockReturnValue("---\nname: cached-skill\n---\nCached body.\n");

    const result1: SkillContentResult = await client.getSkillContent("cached-skill");
    const result2: SkillContentResult = await client.getSkillContent("cached-skill");

    expect(result1.content).toBe("Cached body.\n");
    expect(result2.content).toBe("Cached body.\n");
    // readFileSync should have been called exactly once; second call hits the cache.
    expect(mockReadFileSync).toHaveBeenCalledTimes(1);
  });
});

describe("get_skill_content RPC handler", () => {
  it("returns body text with frontmatter stripped", async () => {
    const { client } = setup([
      makeSkill("my-skill", "/resources/skills/my-skill/SKILL.md"),
    ]);
    mockReadFileSync.mockReturnValue(
      "---\nname: my-skill\ndescription: Does a thing\n---\nThis is the body of my skill.\n",
    );

    const result: SkillContentResult = await client.getSkillContent("my-skill");
    expect(result.content).toBe("This is the body of my skill.\n");
  });

  it("returns body without frontmatter when file has no frontmatter block", async () => {
    const { client } = setup([
      makeSkill("plain-skill", "/resources/skills/plain-skill/SKILL.md"),
    ]);
    mockReadFileSync.mockReturnValue("Just plain body text.");

    const result = await client.getSkillContent("plain-skill");
    expect(result.content).toBe("Just plain body text.");
  });

  it("rejects when skill name is not found", async () => {
    const { client } = setup([
      makeSkill("real-skill", "/resources/skills/real-skill/SKILL.md"),
    ]);

    await expect(client.getSkillContent("no-such-skill")).rejects.toThrow(
      "Skill not found: no-such-skill",
    );
  });

  it("rejects when readFileSync throws", async () => {
    const { client } = setup([
      makeSkill("bad-skill", "/resources/skills/bad-skill/SKILL.md"),
    ]);
    mockReadFileSync.mockImplementation(() => {
      throw new Error("ENOENT: file not found");
    });

    await expect(client.getSkillContent("bad-skill")).rejects.toThrow(
      'Failed to read skill content for "bad-skill"',
    );
  });

  it("rejects when no resource loader is configured", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    // No resourceLoader passed
    createPiRpcServer({ port: port2 as any, runtime });
    const client = new PiRpcClient(port1 as any);

    await expect(client.getSkillContent("any-skill")).rejects.toThrow(
      "Skill not found: any-skill (no resource loader configured)",
    );
  });
});
