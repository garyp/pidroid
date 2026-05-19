/**
 * Slash command router — pure logic for dispatching user-submitted text that
 * starts with `/`.
 *
 * Extracted from ChatView so it can be unit-tested without a DOM environment.
 * ChatView calls `routeSlashCommand` before the regular sendPrompt path.
 */

import { substituteArgs, parseCommandArgs } from "../agent/prompt-args";
import type { SkillContentResult, SlashCommandInfo } from "../pi-rpc/types";

// ---------------------------------------------------------------------------
// Result type — describes what the router wants ChatView to do
// ---------------------------------------------------------------------------

export type SlashCommandAction =
  /** Append a synthetic assistant message (no RPC call). */
  | { type: "show_message"; text: string; isError?: boolean }
  /**
   * Start a fresh agent session. Clears agent context + JSONL (not just the
   * displayed messages). The UI clears naturally when the `session_switched`
   * event fires after the new session is created.
   */
  | { type: "new_session" }
  /** Run a bash command; show result as assistant message. */
  | { type: "run_bash"; command: string }
  /** Fetch skill content then sendPrompt with expanded text. */
  | { type: "run_skill"; skillName: string; argsText: string; originalText: string }
  /** Pass through to sendPrompt unchanged. */
  | { type: "send_prompt"; text: string }
  /** Input did not start with "/" — call the normal prompt path. */
  | { type: "not_a_command" };

// ---------------------------------------------------------------------------
// Pure routing function
// ---------------------------------------------------------------------------

/**
 * Determine the action to take for a submitted text string.
 *
 * @param text - The full text entered by the user.
 * @param commands - The current list of known slash commands (from get_commands).
 * @returns A discriminated union describing what ChatView should do.
 */
export function routeSlashCommand(
  text: string,
  commands: SlashCommandInfo[],
): SlashCommandAction {
  if (!text.startsWith("/")) return { type: "not_a_command" };

  const spaceIdx = text.indexOf(" ");
  const commandToken = spaceIdx === -1 ? text : text.slice(0, spaceIdx);
  const argsText = spaceIdx === -1 ? "" : text.slice(spaceIdx + 1);

  if (commandToken === "/help") {
    const lines = commands.map(
      (c) => `${c.name}${c.description ? `  —  ${c.description}` : ""}`,
    );
    const helpText =
      lines.length > 0
        ? `Available commands:\n${lines.join("\n")}`
        : "No commands available.";
    return { type: "show_message", text: helpText };
  }

  if (commandToken === "/clear") {
    return { type: "new_session" };
  }

  if (commandToken === "/bash") {
    if (!argsText.trim()) {
      return { type: "show_message", text: "Usage: /bash <command>", isError: true };
    }
    return { type: "run_bash", command: argsText };
  }

  if (commandToken.startsWith("/skill:")) {
    const skillName = commandToken.slice("/skill:".length);
    if (!skillName) {
      return { type: "show_message", text: "Usage: /skill:<name> [args]", isError: true };
    }
    return { type: "run_skill", skillName, argsText, originalText: text };
  }

  // Check if it's a known command (extension or other builtin).
  const matchedCommand = commands.find((c) => c.name === commandToken);
  if (!matchedCommand) {
    return {
      type: "show_message",
      text: `Unknown command: ${commandToken}. Type / for a list.`,
      isError: true,
    };
  }

  // Known extension command — pass through to sendPrompt.
  return { type: "send_prompt", text };
}

// ---------------------------------------------------------------------------
// Skill expansion helper (called after fetching skill content)
// ---------------------------------------------------------------------------

/**
 * Expand a skill template with the given argument text.
 * Returns the expanded string ready to be sent as a prompt.
 */
export function expandSkillTemplate(
  skillContent: SkillContentResult,
  argsText: string,
): string {
  const parsedArgs = parseCommandArgs(argsText);
  return substituteArgs(skillContent.content, parsedArgs);
}
