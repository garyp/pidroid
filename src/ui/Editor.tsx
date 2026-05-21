import { useCallback, useEffect, useRef, useState, type ClipboardEvent, type KeyboardEvent } from "react";
import type { ThinkingLevel } from "../pi-rpc/types";
import {
  SlashCommandDropdown,
  type SlashCommand,
} from "./SlashCommandDropdown";
import { getSuggestionsFromAllProviders } from "./autocomplete-registry";

// ── @filename trigger detection ────────────────────────────────────────────────

export type AtFileTriggerResult =
  | { triggered: true; query: string }
  | { triggered: false };

/**
 * Pure function: detect `@<query>` at the end of `text`.
 * Returns `{ triggered: true, query }` when the text ends with `@` followed
 * by one or more non-whitespace characters. Returns `{ triggered: false }`
 * otherwise (no `@`, bare `@` with nothing after, or `@` followed by space).
 */
export function parseAtFileTrigger(text: string): AtFileTriggerResult {
  const match = text.match(/@(\S+)$/);
  if (match && match[1] && match[1].length > 0) {
    return { triggered: true, query: match[1] };
  }
  return { triggered: false };
}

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
  /** File paths to show in the `@filename` autocomplete dropdown. */
  atFileResults?: string[];
  /** Called when the `@query` changes so the parent can fetch matches. */
  onAtFileSearch?: (query: string) => void;
  /** Called when the user pastes an image into the editor; receives the data URL. */
  onImagePaste?: (dataUrl: string) => void;
}

export function Editor({ onSend, onBashSend, disabled, slashCommands = [], thinkingLevel, editorText: _editorText, onEditorReady, atFileResults = [], onAtFileSearch, onImagePaste }: EditorProps) {
  const [value, setValue] = useState("");
  const [highlightedIndex, setHighlightedIndex] = useState(0);
  const [atFileHighlightedIndex, setAtFileHighlightedIndex] = useState(0);
  const [pastedImage, setPastedImage] = useState<string | null>(null);
  const textareaRef = useRef<HTMLTextAreaElement>(null);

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

  // Extension-registered autocomplete suggestions, fetched asynchronously
  // and debounced to avoid rapid async calls on every keystroke.
  const [autocompleteSuggestions, setAutocompleteSuggestions] = useState<SlashCommand[]>([]);
  const debounceRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    if (debounceRef.current) clearTimeout(debounceRef.current);
    debounceRef.current = setTimeout(() => {
      void getSuggestionsFromAllProviders(value).then((results) => {
        setAutocompleteSuggestions(
          results.map((s) => ({ name: s.insertText, description: s.description ?? s.label })),
        );
      });
    }, 150);
    return () => {
      if (debounceRef.current) clearTimeout(debounceRef.current);
    };
  }, [value]);

  // Built-in slash commands filtered by the current slash prefix.
  const builtinFiltered = slashFilter
    ? slashCommands.filter((cmd) => cmd.name.startsWith(slashFilter))
    : [];

  // Extension suggestions that match the slash filter (or any "/" trigger).
  const extFiltered = slashFilter
    ? autocompleteSuggestions.filter((cmd) => cmd.name.startsWith(slashFilter))
    : [];

  const filteredCommands = [...builtinFiltered, ...extFiltered];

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

  // ── @filename autocomplete ─────────────────────────────────────────────────

  const atFileTrigger = parseAtFileTrigger(value);

  // Notify parent when the @query changes so it can fetch file matches.
  const prevAtQueryRef = useRef<string | null>(null);
  useEffect(() => {
    if (atFileTrigger.triggered) {
      if (prevAtQueryRef.current !== atFileTrigger.query) {
        prevAtQueryRef.current = atFileTrigger.query;
        onAtFileSearch?.(atFileTrigger.query);
      }
    } else {
      prevAtQueryRef.current = null;
    }
  }, [atFileTrigger, onAtFileSearch]);

  // Reset @file highlight when results change.
  useEffect(() => {
    setAtFileHighlightedIndex(0);
  }, [atFileResults]);

  const showAtFileDropdown =
    atFileTrigger.triggered && atFileResults.length > 0;

  const selectAtFile = useCallback(
    (filePath: string) => {
      setValue((prev) => {
        const match = prev.match(/@(\S+)$/);
        if (match) {
          const before = prev.slice(0, match.index);
          return `${before}${filePath} `;
        }
        return prev;
      });
    },
    [],
  );

  const onPaste = (e: ClipboardEvent<HTMLTextAreaElement>) => {
    const items = Array.from(e.clipboardData.items);
    const imageItem = items.find((i) => i.type.startsWith("image/"));
    if (!imageItem) return;
    const file = imageItem.getAsFile();
    if (!file) return;
    e.preventDefault();
    const reader = new FileReader();
    reader.onload = () => {
      const dataUrl = reader.result as string;
      setPastedImage(dataUrl);
      onImagePaste?.(dataUrl);
    };
    reader.readAsDataURL(file);
  };

  const submit = () => {
    const text = value.trim();
    if (!text && !pastedImage) return;
    setValue("");
    setDropdownDismissed(false);
    lastDismissedFilter.current = "";
    setPastedImage(null);

    if (text) {
      const prefix = parseBashPrefix(text);
      if (prefix.kind !== "none") {
        // Bash prefix — route to onBashSend instead of onSend so no user message
        // bubble is pushed by the caller for the raw `!cmd` text.
        void onBashSend?.(prefix.command, prefix.kind === "bash-hidden");
        return;
      }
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
    // @file dropdown takes priority when visible.
    if (showAtFileDropdown) {
      if (e.key === "ArrowDown") {
        e.preventDefault();
        setAtFileHighlightedIndex((i) =>
          i < atFileResults.length - 1 ? i + 1 : 0,
        );
        return;
      }
      if (e.key === "ArrowUp") {
        e.preventDefault();
        setAtFileHighlightedIndex((i) =>
          i > 0 ? i - 1 : atFileResults.length - 1,
        );
        return;
      }
      if (e.key === "Enter" || e.key === "Tab") {
        e.preventDefault();
        const filePath = atFileResults[atFileHighlightedIndex];
        if (filePath) selectAtFile(filePath);
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        // Clear results via parent — nothing to dismiss locally since
        // the dropdown re-appears as long as `@query` is in the text.
        // Selecting Escape here just closes without selecting; the parent
        // will stop calling onAtFileSearch once query disappears.
        // For simplicity, treat Escape as a no-op on the @file dropdown
        // (user can backspace the `@` to remove it entirely).
        return;
      }
    }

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
      {showAtFileDropdown && (
        <AtFileDropdown
          results={atFileResults}
          highlightedIndex={atFileHighlightedIndex}
          onSelect={selectAtFile}
          onHighlightChange={setAtFileHighlightedIndex}
        />
      )}
      {showDropdown && (
        <SlashCommandDropdown
          commands={filteredCommands}
          filter=""
          highlightedIndex={highlightedIndex}
          onSelect={selectCommand}
          onDismiss={dismiss}
          onHighlightChange={setHighlightedIndex}
        />
      )}
      {pastedImage && (
        <div className="editor-image-preview" style={{ position: "relative", display: "inline-block", margin: "4px 0" }}>
          <img src={pastedImage} alt="pasted" style={{ maxHeight: 100, maxWidth: 100, display: "block" }} />
          <button
            onClick={() => setPastedImage(null)}
            aria-label="Remove pasted image"
            style={{ position: "absolute", top: 0, right: 0, lineHeight: 1, padding: "2px 4px", fontSize: "0.75rem" }}
          >
            ×
          </button>
        </div>
      )}
      <textarea
        ref={textareaRef}
        value={value}
        onChange={(e) => setValue(e.target.value)}
        onKeyDown={onKeyDown}
        onPaste={onPaste}
        placeholder="Type a message (Enter to send, Shift+Enter for newline)"
        rows={2}
        disabled={disabled}
        aria-autocomplete="list"
        aria-haspopup="listbox"
        aria-expanded={showDropdown || showAtFileDropdown}
      />
      <button
        onClick={submit}
        disabled={disabled || (!value.trim() && !pastedImage)}
        style={{ minWidth: "44px", minHeight: "44px" }}
      >
        Send
      </button>
    </div>
  );
}

// ── AtFileDropdown ─────────────────────────────────────────────────────────────

interface AtFileDropdownProps {
  results: string[];
  highlightedIndex: number;
  onSelect: (filePath: string) => void;
  onHighlightChange: (index: number) => void;
}

/**
 * Dropdown showing `@filename` file-search results above the editor.
 * Mirrors the SlashCommandDropdown block-above-editor pattern.
 * Keyboard navigation is driven by the parent via `highlightedIndex`.
 */
function AtFileDropdown({ results, highlightedIndex, onSelect, onHighlightChange }: AtFileDropdownProps) {
  const listRef = useRef<HTMLUListElement>(null);

  // Scroll highlighted item into view when it changes.
  useEffect(() => {
    if (!listRef.current) return;
    const item = listRef.current.children[highlightedIndex] as HTMLElement | undefined;
    item?.scrollIntoView({ block: "nearest" });
  }, [highlightedIndex]);

  if (results.length === 0) return null;

  const activeId = `at-file-option-${highlightedIndex}`;

  return (
    <ul
      ref={listRef}
      className="slash-dropdown"
      role="listbox"
      aria-label="File search results"
      aria-activedescendant={activeId}
    >
      {results.map((filePath, i) => {
        const isActive = i === highlightedIndex;
        return (
          <li
            key={filePath}
            id={`at-file-option-${i}`}
            role="option"
            aria-selected={isActive}
            className={`slash-dropdown-item${isActive ? " active" : ""}`}
            onPointerDown={(e) => {
              e.preventDefault();
              onSelect(filePath);
            }}
            onMouseEnter={() => onHighlightChange(i)}
          >
            <span className="slash-dropdown-name">{filePath}</span>
          </li>
        );
      })}
    </ul>
  );
}
