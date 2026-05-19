import { useEffect, useRef } from "react";

export interface SlashCommand {
  name: string;
  description?: string;
}

export interface SlashCommandDropdownProps {
  commands: SlashCommand[];
  filter: string;
  highlightedIndex: number;
  onSelect: (cmd: string) => void;
  onDismiss: () => void;
  onHighlightChange: (index: number) => void;
}

/**
 * Dropdown overlay showing slash commands that match `filter`.
 * Renders nothing when there are zero matches.
 *
 * Keyboard navigation (↑/↓/Enter/Tab/Escape) is driven by the parent via
 * `highlightedIndex` + `onHighlightChange`; the parent must intercept key
 * events on the textarea and call those callbacks.
 *
 * Positioning: `position: absolute; bottom: 100%; left: 0` so it floats above
 * the editor without pushing content down on small mobile screens.
 */
export function SlashCommandDropdown({
  commands,
  filter,
  highlightedIndex,
  onSelect,
  onHighlightChange,
}: SlashCommandDropdownProps) {
  const filtered = commands.filter((cmd) =>
    cmd.name.startsWith(filter),
  );

  const listRef = useRef<HTMLUListElement>(null);

  // Scroll the highlighted item into view when it changes.
  useEffect(() => {
    if (!listRef.current) return;
    const item = listRef.current.children[highlightedIndex] as
      | HTMLElement
      | undefined;
    item?.scrollIntoView({ block: "nearest" });
  }, [highlightedIndex]);

  if (filtered.length === 0) return null;

  const activeId = `slash-cmd-option-${highlightedIndex}`;

  return (
    <ul
      ref={listRef}
      className="slash-dropdown"
      role="listbox"
      aria-label="Slash commands"
      aria-activedescendant={activeId}
    >
      {filtered.map((cmd, i) => {
        const isActive = i === highlightedIndex;
        return (
          <li
            key={cmd.name}
            id={`slash-cmd-option-${i}`}
            role="option"
            aria-selected={isActive}
            className={`slash-dropdown-item${isActive ? " active" : ""}`}
            // Use pointer-down instead of click so a tap on mobile doesn't
            // lose focus from the textarea before onSelect fires.
            onPointerDown={(e) => {
              e.preventDefault();
              onSelect(cmd.name);
            }}
            onMouseEnter={() => onHighlightChange(i)}
          >
            <span className="slash-dropdown-name">{cmd.name}</span>
            {cmd.description && (
              <span className="slash-dropdown-desc">{cmd.description}</span>
            )}
          </li>
        );
      })}
    </ul>
  );
}
