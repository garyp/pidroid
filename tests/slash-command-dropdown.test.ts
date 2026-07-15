/**
 * Unit tests for slash command dropdown logic.
 *
 * These tests cover the pure filtering and state-derivation logic that lives
 * in Editor.tsx / SlashCommandDropdown.tsx without requiring a DOM renderer.
 */
import { describe, expect, it } from "vitest";
import type { SlashCommand } from "../src/ui/SlashCommandDropdown";

// ---------------------------------------------------------------------------
// Pure helpers replicated from Editor.tsx for testability
// ---------------------------------------------------------------------------

const COMMANDS: SlashCommand[] = [
  { name: "/help", description: "Show available commands" },
  { name: "/clear", description: "Clear the chat history" },
  { name: "/share", description: "Share the current session" },
];

/** Derive the slash filter from an editor value. */
function deriveSlashFilter(value: string): string {
  if (value.startsWith("/") && !/\s/.test(value)) return value;
  return "";
}

/** Filter commands that start with the given filter string. */
function filterCommands(
  commands: SlashCommand[],
  filter: string,
): SlashCommand[] {
  if (!filter) return [];
  return commands.filter((cmd) => cmd.name.startsWith(filter));
}

/** Clamp a highlight index within bounds, wrapping around. */
function moveHighlight(
  current: number,
  direction: "up" | "down",
  total: number,
): number {
  if (total === 0) return 0;
  if (direction === "down") return current < total - 1 ? current + 1 : 0;
  return current > 0 ? current - 1 : total - 1;
}

// ---------------------------------------------------------------------------
// Filter derivation
// ---------------------------------------------------------------------------

describe("deriveSlashFilter", () => {
  it("returns the value when it starts with /", () => {
    expect(deriveSlashFilter("/")).toBe("/");
    expect(deriveSlashFilter("/h")).toBe("/h");
    expect(deriveSlashFilter("/help")).toBe("/help");
  });

  it("returns empty when value does not start with /", () => {
    expect(deriveSlashFilter("hello")).toBe("");
    expect(deriveSlashFilter("")).toBe("");
  });

  it("returns empty when value starts with / but contains whitespace (args mode)", () => {
    expect(deriveSlashFilter("/help ")).toBe("");
    expect(deriveSlashFilter("/help arg")).toBe("");
  });
});

// ---------------------------------------------------------------------------
// Command filtering
// ---------------------------------------------------------------------------

describe("filterCommands", () => {
  it("returns all commands when filter is /", () => {
    expect(filterCommands(COMMANDS, "/")).toHaveLength(3);
  });

  it("filters to matching prefix", () => {
    expect(filterCommands(COMMANDS, "/h")).toEqual([COMMANDS[0]]);
    expect(filterCommands(COMMANDS, "/c")).toEqual([COMMANDS[1]]);
    expect(filterCommands(COMMANDS, "/s")).toEqual([COMMANDS[2]]);
  });

  it("returns exact match", () => {
    expect(filterCommands(COMMANDS, "/help")).toEqual([COMMANDS[0]]);
  });

  it("returns empty for no matches", () => {
    expect(filterCommands(COMMANDS, "/z")).toHaveLength(0);
    expect(filterCommands(COMMANDS, "/xyz")).toHaveLength(0);
  });

  it("returns empty when filter is empty", () => {
    expect(filterCommands(COMMANDS, "")).toHaveLength(0);
  });
});

// ---------------------------------------------------------------------------
// Keyboard navigation — highlight movement
// ---------------------------------------------------------------------------

describe("moveHighlight", () => {
  it("moves down within list", () => {
    expect(moveHighlight(0, "down", 3)).toBe(1);
    expect(moveHighlight(1, "down", 3)).toBe(2);
  });

  it("wraps around at bottom", () => {
    expect(moveHighlight(2, "down", 3)).toBe(0);
  });

  it("moves up within list", () => {
    expect(moveHighlight(2, "up", 3)).toBe(1);
    expect(moveHighlight(1, "up", 3)).toBe(0);
  });

  it("wraps around at top", () => {
    expect(moveHighlight(0, "up", 3)).toBe(2);
  });

  it("returns 0 when list is empty", () => {
    expect(moveHighlight(0, "down", 0)).toBe(0);
    expect(moveHighlight(0, "up", 0)).toBe(0);
  });
});

// ---------------------------------------------------------------------------
// Selection — after select, input becomes "<cmd> "
// ---------------------------------------------------------------------------

describe("selection value", () => {
  it("appends a space after the selected command name", () => {
    const selected = "/help";
    const newValue = selected + " ";
    expect(newValue).toBe("/help ");
    // After the space the filter would be empty → dropdown hidden.
    expect(deriveSlashFilter(newValue)).toBe("");
  });
});

// ---------------------------------------------------------------------------
// SlashCommand type — description is optional (Item 2: type ladder fix)
// ---------------------------------------------------------------------------

describe("SlashCommand optional description", () => {
  it("accepts a command with description present", () => {
    const cmd: SlashCommand = { name: "/help", description: "Show available commands" };
    expect(cmd.description).toBe("Show available commands");
  });

  it("accepts a command without description (optional field)", () => {
    const cmd: SlashCommand = { name: "/no-desc" };
    expect(cmd.description).toBeUndefined();
  });

  it("filterCommands works with commands that have no description", () => {
    const mixed: SlashCommand[] = [
      { name: "/with-desc", description: "Has a description" },
      { name: "/no-desc" },
    ];
    const results = filterCommands(mixed, "/");
    expect(results).toHaveLength(2);
    expect(results[1]!.description).toBeUndefined();
  });
});
