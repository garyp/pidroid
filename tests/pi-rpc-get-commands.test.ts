/**
 * Phase 5 / T2: unit tests for the `get_commands` RPC handler.
 *
 * Verifies that the handler:
 * - Returns the three hard-coded built-in commands.
 * - Includes a `/skill:<name>` entry for each skill from resourceLoader.getSkills().
 * - Skips skills with disableModelInvocation: true.
 * - Includes extension-contributed commands from extensionRunner.getRegisteredCommands().
 * - Propagates getSkills() errors to the RPC caller (fail-fast).
 */
import { describe, expect, it, vi } from "vitest";
import { createPiRpcServer } from "../src/agent/pi-rpc-server";
import type { SlashCommandInfo } from "../src/pi-rpc/types";
import { createInMemoryChannel } from "./helpers/in-memory-channel";
import { PiRpcClient } from "../src/pi-rpc/client";

// ---------------------------------------------------------------------------
// node-fs stub mock
// ---------------------------------------------------------------------------
vi.mock("../src/stubs/node-fs", () => ({
  existsSync: vi.fn().mockReturnValue(false),
  statSync: vi.fn(),
  unlinkSync: vi.fn(),
  readFileSync: vi.fn().mockReturnValue(new Uint8Array()),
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
// Helpers
// ---------------------------------------------------------------------------

function makeSkill(name: string, description: string, disableModelInvocation = false) {
  return {
    name,
    description,
    filePath: `/resources/skills/${name}/SKILL.md`,
    baseDir: `/resources/skills/${name}`,
    sourceInfo: {},
    disableModelInvocation,
  } as any;
}

function makeResolvedCommand(invocationName: string, description?: string) {
  return { invocationName, description, name: invocationName, sourceInfo: {} } as any;
}

function makeFakeSession(
  overrides: {
    getRegisteredCommands?: () => ReturnType<typeof makeResolvedCommand>[];
    extensionRunner?: unknown;
  } = {},
) {
  const extensionRunner = overrides.extensionRunner ?? {
    onError: vi.fn().mockReturnValue(() => {}),
    getRegisteredCommands: overrides.getRegisteredCommands ?? vi.fn().mockReturnValue([]),
  };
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
    extensionRunner,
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

function makeResourceLoader(skills: ReturnType<typeof makeSkill>[], throwOnGetSkills = false) {
  return {
    getSkills: vi.fn(() => {
      if (throwOnGetSkills) throw new Error("getSkills failed: storage corrupt");
      return { skills, diagnostics: [] };
    }),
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

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

describe("get_commands RPC handler", () => {
  it("returns the three built-in commands when no resourceLoader is supplied", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    createPiRpcServer({ port: port2 as any, runtime });
    const client = new PiRpcClient(port1 as any);

    const commands = await client.sendGetCommands();
    const names = commands.map((c) => c.name);
    expect(names).toContain("/bash");
    expect(names).toContain("/help");
    expect(names).toContain("/clear");
    for (const cmd of commands) {
      expect(cmd.source).toBe("builtin");
    }
  });

  it("includes /skill:<name> for each skill with model invocation enabled", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    const resourceLoader = makeResourceLoader([
      makeSkill("my-skill", "Does a thing", false),
      makeSkill("another-skill", "Does something else", false),
    ]);
    createPiRpcServer({ port: port2 as any, runtime, resourceLoader });
    const client = new PiRpcClient(port1 as any);

    const commands = await client.sendGetCommands();
    const skillCommands = commands.filter((c) => c.source === "skill");
    expect(skillCommands).toHaveLength(2);
    expect(skillCommands.find((c) => c.name === "/skill:my-skill")).toBeDefined();
    expect(skillCommands.find((c) => c.name === "/skill:another-skill")).toBeDefined();
  });

  it("skips skills with disableModelInvocation: true", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    const resourceLoader = makeResourceLoader([
      makeSkill("ui-only-skill", "No LLM invocation", true),
      makeSkill("normal-skill", "Normal", false),
    ]);
    createPiRpcServer({ port: port2 as any, runtime, resourceLoader });
    const client = new PiRpcClient(port1 as any);

    const commands = await client.sendGetCommands();
    const skillCommands = commands.filter((c) => c.source === "skill");
    expect(skillCommands).toHaveLength(1);
    expect(skillCommands[0]!.name).toBe("/skill:normal-skill");
    const disabledSkillEntry = commands.find((c) => c.name === "/skill:ui-only-skill");
    expect(disabledSkillEntry).toBeUndefined();
  });

  it("includes extension-contributed commands from extensionRunner.getRegisteredCommands()", async () => {
    // pi-coding-agent's invocationName is the bare command name (no slash);
    // the server prepends "/" so the wire shape matches builtins + skills.
    // The fixture uses the real bare shape so this test exercises that path.
    const { port1, port2 } = createInMemoryChannel();
    const session = makeFakeSession({
      getRegisteredCommands: vi.fn().mockReturnValue([
        makeResolvedCommand("my-extension-cmd", "Extension command"),
        makeResolvedCommand("another-ext-cmd"),
      ]),
    });
    const runtime = makeFakeRuntime(session);
    const resourceLoader = makeResourceLoader([]);
    createPiRpcServer({ port: port2 as any, runtime, resourceLoader });
    const client = new PiRpcClient(port1 as any);

    const commands = await client.sendGetCommands();
    const extCommands = commands.filter((c) => c.source === "extension");
    expect(extCommands).toHaveLength(2);
    // Server should have prepended "/" to make the wire name match the router.
    expect(extCommands.find((c) => c.name === "/my-extension-cmd")).toBeDefined();
    expect(extCommands.find((c) => c.name === "/another-ext-cmd")).toBeDefined();
  });

  it("does not double-prepend slash when invocationName already has one", async () => {
    // Defensive: if pi-coding-agent ever changes to include the slash itself,
    // we should not produce "//foo".
    const { port1, port2 } = createInMemoryChannel();
    const session = makeFakeSession({
      getRegisteredCommands: vi.fn().mockReturnValue([
        makeResolvedCommand("/already-slashed"),
      ]),
    });
    const runtime = makeFakeRuntime(session);
    const resourceLoader = makeResourceLoader([]);
    createPiRpcServer({ port: port2 as any, runtime, resourceLoader });
    const client = new PiRpcClient(port1 as any);

    const commands = await client.sendGetCommands();
    const extCommands = commands.filter((c) => c.source === "extension");
    expect(extCommands.find((c) => c.name === "/already-slashed")).toBeDefined();
    expect(extCommands.find((c) => c.name === "//already-slashed")).toBeUndefined();
  });

  it("propagates getSkills() errors to the RPC caller", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    const resourceLoader = makeResourceLoader([], true /* throwOnGetSkills */);
    createPiRpcServer({ port: port2 as any, runtime, resourceLoader });
    const client = new PiRpcClient(port1 as any);

    await expect(client.sendGetCommands()).rejects.toThrow("getSkills failed: storage corrupt");
  });

  it("result has correct SlashCommandInfo shape for skills", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    const resourceLoader = makeResourceLoader([
      makeSkill("cool-skill", "A cool skill", false),
    ]);
    createPiRpcServer({ port: port2 as any, runtime, resourceLoader });
    const client = new PiRpcClient(port1 as any);

    const commands = await client.sendGetCommands();
    const skillCmd = commands.find((c) => c.name === "/skill:cool-skill") as SlashCommandInfo;
    expect(skillCmd).toBeDefined();
    expect(skillCmd.source).toBe("skill");
    expect(skillCmd.description).toBe("A cool skill");
  });
});
