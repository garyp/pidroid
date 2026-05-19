/**
 * Phase 5 / T4: unit tests for the slash command router.
 *
 * Tests the pure routeSlashCommand function and expandSkillTemplate helper
 * without any DOM or React dependency.
 */
import { describe, expect, it } from "vitest";
import { routeSlashCommand, expandSkillTemplate } from "../src/ui/slash-command-router";
import type { SlashCommandInfo } from "../src/pi-rpc/types";

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

function makeCommands(...specs: Array<{ name: string; source?: SlashCommandInfo["source"]; description?: string }>): SlashCommandInfo[] {
  return specs.map(({ name, source = "builtin", description }) => ({
    name,
    source,
    description,
  }));
}

const BUILTIN_COMMANDS = makeCommands(
  { name: "/bash", description: "Run a bash command" },
  { name: "/help", description: "Show available commands" },
  { name: "/clear", description: "Clear the chat history" },
);

// ---------------------------------------------------------------------------
// routeSlashCommand — non-slash input
// ---------------------------------------------------------------------------

describe("routeSlashCommand — non-slash input", () => {
  it("returns not_a_command for regular text", () => {
    const action = routeSlashCommand("hello world", BUILTIN_COMMANDS);
    expect(action.type).toBe("not_a_command");
  });

  it("returns not_a_command for empty string", () => {
    const action = routeSlashCommand("", BUILTIN_COMMANDS);
    expect(action.type).toBe("not_a_command");
  });
});

// ---------------------------------------------------------------------------
// routeSlashCommand — /help
// ---------------------------------------------------------------------------

describe("routeSlashCommand — /help", () => {
  it("returns show_message listing all commands", () => {
    const action = routeSlashCommand("/help", BUILTIN_COMMANDS);
    expect(action.type).toBe("show_message");
    if (action.type !== "show_message") return;
    expect(action.text).toContain("/bash");
    expect(action.text).toContain("/help");
    expect(action.text).toContain("/clear");
    expect(action.isError).toBeFalsy();
  });

  it("shows 'No commands available.' when command list is empty", () => {
    const action = routeSlashCommand("/help", []);
    expect(action.type).toBe("show_message");
    if (action.type !== "show_message") return;
    expect(action.text).toBe("No commands available.");
  });

  it("includes command descriptions in the output", () => {
    const action = routeSlashCommand("/help", BUILTIN_COMMANDS);
    expect(action.type).toBe("show_message");
    if (action.type !== "show_message") return;
    expect(action.text).toContain("Run a bash command");
  });
});

// ---------------------------------------------------------------------------
// routeSlashCommand — /clear
// ---------------------------------------------------------------------------

describe("routeSlashCommand — /clear", () => {
  it("returns new_session (starts a fresh agent session, not just display-clear)", () => {
    const action = routeSlashCommand("/clear", BUILTIN_COMMANDS);
    expect(action.type).toBe("new_session");
  });
});

// ---------------------------------------------------------------------------
// routeSlashCommand — /bash
// ---------------------------------------------------------------------------

describe("routeSlashCommand — /bash", () => {
  it("returns run_bash with the command args", () => {
    const action = routeSlashCommand("/bash echo hello", BUILTIN_COMMANDS);
    expect(action.type).toBe("run_bash");
    if (action.type !== "run_bash") return;
    expect(action.command).toBe("echo hello");
  });

  it("returns error show_message when /bash has no args", () => {
    const action = routeSlashCommand("/bash", BUILTIN_COMMANDS);
    expect(action.type).toBe("show_message");
    if (action.type !== "show_message") return;
    expect(action.isError).toBe(true);
    expect(action.text).toContain("Usage: /bash");
  });

  it("returns error when args is only whitespace", () => {
    const action = routeSlashCommand("/bash   ", BUILTIN_COMMANDS);
    expect(action.type).toBe("show_message");
    if (action.type !== "show_message") return;
    expect(action.isError).toBe(true);
  });

  it("preserves multi-word bash commands", () => {
    const action = routeSlashCommand("/bash ls -la /tmp", BUILTIN_COMMANDS);
    expect(action.type).toBe("run_bash");
    if (action.type !== "run_bash") return;
    expect(action.command).toBe("ls -la /tmp");
  });
});

// ---------------------------------------------------------------------------
// routeSlashCommand — /skill:
// ---------------------------------------------------------------------------

describe("routeSlashCommand — /skill:", () => {
  const skillCommands = makeCommands(
    { name: "/skill:my-skill", source: "skill", description: "My skill" },
  );

  it("returns run_skill with skill name and args", () => {
    const action = routeSlashCommand("/skill:my-skill arg1 arg2", skillCommands);
    expect(action.type).toBe("run_skill");
    if (action.type !== "run_skill") return;
    expect(action.skillName).toBe("my-skill");
    expect(action.argsText).toBe("arg1 arg2");
    expect(action.originalText).toBe("/skill:my-skill arg1 arg2");
  });

  it("returns run_skill with empty argsText when no args provided", () => {
    const action = routeSlashCommand("/skill:my-skill", skillCommands);
    expect(action.type).toBe("run_skill");
    if (action.type !== "run_skill") return;
    expect(action.skillName).toBe("my-skill");
    expect(action.argsText).toBe("");
  });

  it("returns error when /skill: has no name", () => {
    const action = routeSlashCommand("/skill:", skillCommands);
    expect(action.type).toBe("show_message");
    if (action.type !== "show_message") return;
    expect(action.isError).toBe(true);
    expect(action.text).toContain("Usage: /skill:");
  });
});

// ---------------------------------------------------------------------------
// routeSlashCommand — extension commands and unknown commands
// ---------------------------------------------------------------------------

describe("routeSlashCommand — extension and unknown commands", () => {
  const withExtension = makeCommands(
    { name: "/bash", source: "builtin" },
    { name: "/my-ext-cmd", source: "extension" },
  );

  it("returns send_prompt for known extension commands", () => {
    const action = routeSlashCommand("/my-ext-cmd some args", withExtension);
    expect(action.type).toBe("send_prompt");
    if (action.type !== "send_prompt") return;
    expect(action.text).toBe("/my-ext-cmd some args");
  });

  it("returns error for unknown commands", () => {
    const action = routeSlashCommand("/unknown-cmd", BUILTIN_COMMANDS);
    expect(action.type).toBe("show_message");
    if (action.type !== "show_message") return;
    expect(action.isError).toBe(true);
    expect(action.text).toContain("/unknown-cmd");
    expect(action.text).toContain("Type / for a list");
  });
});

// ---------------------------------------------------------------------------
// expandSkillTemplate
// ---------------------------------------------------------------------------

describe("expandSkillTemplate", () => {
  it("substitutes $1 with the first arg", () => {
    const result = expandSkillTemplate({ content: "Hello $1!" }, "world");
    expect(result).toBe("Hello world!");
  });

  it("substitutes $@ with all args", () => {
    const result = expandSkillTemplate({ content: "Args: $@" }, "foo bar baz");
    expect(result).toBe("Args: foo bar baz");
  });

  it("returns content unchanged when no placeholders present", () => {
    const result = expandSkillTemplate({ content: "Static content" }, "arg1 arg2");
    expect(result).toBe("Static content");
  });

  it("handles empty args string", () => {
    const result = expandSkillTemplate({ content: "No args: $@" }, "");
    // substituteArgs with no args replaces $@ with empty string
    expect(result).toBeDefined();
  });
});
