import type React from "react";
import { useCopyToClipboard } from "./useCopyToClipboard";
import type { CopyStatus } from "./useCopyToClipboard";

const LABEL: Record<CopyStatus, string> = {
  idle: "Copy",
  copied: "Copied",
  error: "Copy failed",
};

/**
 * Low-emphasis copy affordance. Copies the message SOURCE text (v1: whole
 * message). Extension point: a future per-code-block variant would render one
 * CopyButton per fenced block with that block's raw text instead of the whole
 * message — keep this component text-agnostic so it can be reused there.
 */
export function CopyButton({ text, className }: { text: string; className?: string }) {
  const { status, copy } = useCopyToClipboard();
  const onClick = (e: React.MouseEvent) => {
    // Don't let the copy click bubble into a message card's own click handler
    // (e.g. a collapsible tool/thinking block toggle).
    e.stopPropagation();
    void copy(text);
  };
  return (
    <>
      <button
        type="button"
        className={`copy-button${className ? ` ${className}` : ""}`}
        aria-label="Copy message"
        title="Copy message"
        data-copy-status={status}
        onClick={onClick}
      >
        {LABEL[status]}
      </button>
      <span className="visually-hidden" role="status" aria-live="polite">
        {status === "copied" ? "Copied" : status === "error" ? "Copy failed" : ""}
      </span>
    </>
  );
}
