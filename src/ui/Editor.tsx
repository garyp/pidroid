import { useCallback, useEffect, useRef, useState, type KeyboardEvent } from "react";
import type { ThinkingLevel } from "../pi-rpc/types";
import {
  SlashCommandDropdown,
  type SlashCommand,
} from "./SlashCommandDropdown";

// ── Bash prefix detection ──────────────────────────────────────────────────────

export type BashPrefixResult =
  | { kind: "bash"; command: string }
  | { kind: "bash-hidden"; command: string }
  | { kind: "none" };

/**
 * Pure function: detect `!cmd` (visible bash) vs `!!cmd` (hidden bash) vs plain text.
 * `!!` is checked first so it doesn't accidentally match the `!` branch.
 */
export function parseBashPrefix(text: string): BashPrefixResult {
  if (text.startsWith("!!") && text.slice(2).trim()) {
    return { kind: "bash-hidden", command: text.slice(2).trim() };
  }
  if (text.startsWith("!") && text.slice(1).trim()) {
    return { kind: "bash", command: text.slice(1).trim() };
  }
  return { kind: "none" };
}

// ── EditorApi — exposed to Phase 9 setEditorComponent ─────────────────────────

export interface EditorApi {
  setText: (text: string) => void;
  clearText: () => void;
}

// ── EditorProps ────────────────────────────────────────────────────────────────

export interface EditorProps {
  onSend: (text: string) => void | Promise<void>;
  /** Called when the user submits a `!cmd` or `!!cmd` prefix.  `hidden` is
   *  true for `!!` (bash-hidden) — ChatView decides whether to push a visible
   *  entry or silently discard. */
  onBashSend?: (command: string, hidden: boolean) => void | Promise<void>;
  disabled: boolean;
  /** Available slash commands; undefined means not yet loaded. */
  slashCommands?: SlashCommand[];
  /** Controls border colour of the textarea container. Defaults to `var(--thinking-off)`. */
  thinkingLevel?: ThinkingLevel;
  /** Controlled value override from extensions (Phase 9 `setEditorText`). */
  editorText?: string;
  /** Called once on mount with an API object; Phase 9 `setEditorComponent` hook. */
  onEditorReady?: (api: EditorApi) => void;
}

export function Editor({ onSend, onBashSend, disabled, slashCommands = [], thinkingLevel, editorText: _editorText, onEditorReady }: EditorProps) {
  const [value, setValue] = useState("");
  const [highlightedIndex, setHighlightedIndex] = useState(0);

  // Whether the dropdown is visible. Toggled off by Escape or a selection,
  // and re-triggered whenever the input starts with "/" again after a dismiss.
  const [dropdownDismissed, setDropdownDismissed] = useState(false);

  // Track the filter used when the dropdown was last dismissed so that
  // backspacing to a previously-dismissed prefix re-shows it.
  const lastDismissedFilter = useRef<string>("");

  // Derive the slash filter from the current value.
  // Only show the dropdown when the value starts with "/" and contains no
  // whitespace after the slash — once the user has typed a space (starting
  // to enter arguments), hide the dropdown.
  const slashFilter = value.startsWith("/") && !/\s/.test(value)
    ? value
    : "";

  // Re-show the dropdown if the filter changes from what was dismissed.
  useEffect(() => {
    if (slashFilter !== lastDismissedFilter.current) {
      setDropdownDismissed(false);
    }
  }, [slashFilter]);

  // Reset highlight to top whenever the filter changes.
  useEffect(() => {
    setHighlightedIndex(0);
  }, [slashFilter]);

  const filteredCommands = slashFilter
    ? slashCommands.filter((cmd) => cmd.name.startsWith(slashFilter))
    : [];

  const showDropdown =
    slashFilter.length > 0 &&
    filteredCommands.length > 0 &&
    !dropdownDismissed;

  const dismiss = useCallback(() => {
    setDropdownDismissed(true);
    lastDismissedFilter.current = slashFilter;
  }, [slashFilter]);

  const selectCommand = useCallback(
    (cmd: string) => {
      setValue(cmd + " ");
      setDropdownDismissed(true);
      lastDismissedFilter.current = "";
    },
    [],
  );

  const submit = () => {
    const text = value.trim();
    if (!text) return;
    setValue("");
    setDropdownDismissed(false);
    lastDismissedFilter.current = "";

    const prefix = parseBashPrefix(text);
    if (prefix.kind !== "none") {
      // Bash prefix — route to onBashSend instead of onSend so no user message
      // bubble is pushed by the caller for the raw `!cmd` text.
      void onBashSend?.(prefix.command, prefix.kind === "bash-hidden");
      return;
    }

    void onSend(text);
  };

  // Expose EditorApi to parent once on mount (Phase 9 setEditorComponent hook).
  useEffect(() => {
    if (onEditorReady) {
      onEditorReady({ setText: setValue, clearText: () => setValue("") });
    }
    // Intentionally empty dep array — fire once on mount only.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Thinking-level border colour — defaults to --thinking-off when no level set.
  const borderColor = thinkingLevel
    ? `var(--thinking-${thinkingLevel})`
    : "var(--thinking-off)";

  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (showDropdown) {
      if (e.key === "ArrowDown") {
        e.preventDefault();
        setHighlightedIndex((i) =>
          i < filteredCommands.length - 1 ? i + 1 : 0,
        );
        return;
      }
      if (e.key === "ArrowUp") {
        e.preventDefault();
        setHighlightedIndex((i) =>
          i > 0 ? i - 1 : filteredCommands.length - 1,
        );
        return;
      }
      if (e.key === "Enter" || e.key === "Tab") {
        e.preventDefault();
        const cmd = filteredCommands[highlightedIndex];
        if (cmd) selectCommand(cmd.name);
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        dismiss();
        return;
      }
    }

    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      if (!disabled) submit();
    }
  };

  return (
    <div className="editor" style={{ borderColor }}>
      {showDropdown && (
        <SlashCommandDropdown
          commands={slashCommands}
          filter={slashFilter}
          highlightedIndex={highlightedIndex}
          onSelect={selectCommand}
          onDismiss={dismiss}
          onHighlightChange={setHighlightedIndex}
        />
      )}
      <textarea
        value={value}
        onChange={(e) => setValue(e.target.value)}
        onKeyDown={onKeyDown}
        placeholder="Type a message (Enter to send, Shift+Enter for newline)"
        rows={2}
        disabled={disabled}
        aria-autocomplete="list"
        aria-haspopup="listbox"
        aria-expanded={showDropdown}
      />
      <button
        onClick={submit}
        disabled={disabled || !value.trim()}
        style={{ minWidth: "44px", minHeight: "44px" }}
      >
        Send
      </button>
    </div>
  );
}
