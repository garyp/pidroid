/**
 * SkillInvocationMessage.tsx — inline tag-style display for skill invocations
 *
 * Design spec §5.1: renders as an inline tag like "⚙ /skill:brainstorming new widget"
 * replacing the raw user message text when a skill slash command is sent.
 */

interface SkillInvocationMessageProps {
  skillName: string;
  argsText?: string;
}

export function SkillInvocationMessage({ skillName, argsText }: SkillInvocationMessageProps) {
  return (
    <div
      className="msg-skill-invocation"
      style={{
        display: "inline-flex",
        alignItems: "center",
        gap: "4px",
        background: "var(--accent-dim)",
        color: "var(--accent)",
        borderRadius: "4px",
        padding: "4px 10px",
        margin: "4px 8px",
        fontSize: "0.85em",
        fontFamily: "monospace",
      }}
    >
      <span>⚙</span>
      <span>/skill:{skillName}{argsText ? ` ${argsText}` : ""}</span>
    </div>
  );
}
