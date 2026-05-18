import { useEffect, useState } from "react";
import type { SessionInfo } from "@earendil-works/pi-coding-agent";

export type SessionAction = "rename" | "fork" | "export" | "delete";

export interface SessionListProps {
  sessions: SessionInfo[];
  activeSessionPath?: string;
  onSwitch: (path: string) => void;
  onAction: (action: SessionAction, session: SessionInfo) => void;
}

/**
 * Presentational component. Renders a flat list of sessions.
 * No Pi RPC calls inside — delegates via onSwitch and onAction callbacks.
 */
export function SessionList({
  sessions,
  activeSessionPath,
  onSwitch,
  onAction,
}: SessionListProps) {
  const [openMenuPath, setOpenMenuPath] = useState<string | null>(null);

  // Dismiss menu on Escape or click-outside while any menu is open
  useEffect(() => {
    if (openMenuPath === null) return;

    function handleKeyDown(e: KeyboardEvent) {
      if (e.key === "Escape") setOpenMenuPath(null);
    }
    function handleClickOutside() {
      setOpenMenuPath(null);
    }

    document.addEventListener("keydown", handleKeyDown);
    document.addEventListener("click", handleClickOutside);
    return () => {
      document.removeEventListener("keydown", handleKeyDown);
      document.removeEventListener("click", handleClickOutside);
    };
  }, [openMenuPath]);

  if (sessions.length === 0) {
    return <div className="session-list-empty">No sessions yet.</div>;
  }

  return (
    <ul className="session-list" style={{ listStyle: "none", padding: 0, margin: 0 }}>
      {sessions.map((session) => {
        const isActive = session.path === activeSessionPath;
        const label =
          session.name ||
          (session.firstMessage ? session.firstMessage.slice(0, 40) : null) ||
          session.id.slice(0, 8);
        const modifiedLabel = formatRelative(session.modified);
        const menuOpen = openMenuPath === session.path;

        return (
          <li
            key={session.path}
            className={`session-row${isActive ? " active" : ""}`}
            style={{ display: "flex", alignItems: "center", padding: "8px 4px", borderBottom: "1px solid var(--border)" }}
          >
            {/* Main row tap/click — switch to session */}
            <button
              className="session-row-label"
              style={{
                flex: 1,
                textAlign: "left",
                background: "none",
                border: "none",
                cursor: "pointer",
                fontWeight: isActive ? "bold" : "normal",
                padding: "0 4px",
              }}
              onClick={() => onSwitch(session.path)}
              aria-current={isActive ? "true" : undefined}
            >
              <span className="session-name">{label}</span>
              <span
                className="session-modified"
                style={{ marginLeft: "8px", fontSize: "0.75em", opacity: 0.6 }}
              >
                {modifiedLabel}
              </span>
            </button>

            {/* Three-dot menu */}
            <div style={{ position: "relative" }}>
              <button
                className="session-menu-btn"
                aria-label="Session actions"
                aria-haspopup="menu"
                aria-expanded={menuOpen}
                style={{ background: "none", border: "none", cursor: "pointer", padding: "4px 8px" }}
                onClick={(e) => {
                  e.stopPropagation();
                  setOpenMenuPath(menuOpen ? null : session.path);
                }}
              >
                ⋮
              </button>
              {menuOpen && (
                <ul
                  className="session-menu"
                  role="menu"
                  style={{
                    position: "absolute",
                    right: 0,
                    top: "100%",
                    background: "var(--bg-elevated)",
                    border: "1px solid var(--border)",
                    borderRadius: "4px",
                    listStyle: "none",
                    padding: "4px 0",
                    margin: 0,
                    zIndex: 100,
                    minWidth: "140px",
                  }}
                >
                  {/* Rename — only active session (setSessionName operates on active session) */}
                  <li role="menuitem">
                    <button
                      className="session-menu-item"
                      disabled={!isActive}
                      title={isActive ? undefined : "Can only rename the active session"}
                      style={{
                        width: "100%",
                        textAlign: "left",
                        background: "none",
                        border: "none",
                        cursor: isActive ? "pointer" : "not-allowed",
                        padding: "6px 12px",
                        opacity: isActive ? 1 : 0.4,
                      }}
                      onClick={() => {
                        setOpenMenuPath(null);
                        onAction("rename", session);
                      }}
                    >
                      Rename
                    </button>
                  </li>
                  {/* Fork (clone at leaf) — only active session */}
                  <li role="menuitem">
                    <button
                      className="session-menu-item"
                      disabled={!isActive}
                      title={isActive ? undefined : "Can only fork the active session"}
                      style={{
                        width: "100%",
                        textAlign: "left",
                        background: "none",
                        border: "none",
                        cursor: isActive ? "pointer" : "not-allowed",
                        padding: "6px 12px",
                        opacity: isActive ? 1 : 0.4,
                      }}
                      onClick={() => {
                        setOpenMenuPath(null);
                        onAction("fork", session);
                      }}
                    >
                      Fork (at leaf)
                    </button>
                  </li>
                  {/* Export JSONL — any session */}
                  <li role="menuitem">
                    <button
                      className="session-menu-item"
                      style={{
                        width: "100%",
                        textAlign: "left",
                        background: "none",
                        border: "none",
                        cursor: "pointer",
                        padding: "6px 12px",
                      }}
                      onClick={() => {
                        setOpenMenuPath(null);
                        onAction("export", session);
                      }}
                    >
                      Export JSONL
                    </button>
                  </li>
                  {/* Delete — any session */}
                  <li role="menuitem">
                    <button
                      className="session-menu-item"
                      style={{
                        width: "100%",
                        textAlign: "left",
                        background: "none",
                        border: "none",
                        cursor: "pointer",
                        padding: "6px 12px",
                        color: "var(--error)",
                      }}
                      onClick={() => {
                        setOpenMenuPath(null);
                        onAction("delete", session);
                      }}
                    >
                      Delete
                    </button>
                  </li>
                </ul>
              )}
            </div>
          </li>
        );
      })}
    </ul>
  );
}

/**
 * Format a date (or ISO string) as a human-friendly relative label like
 * "2h ago", "3d ago", falling back to locale date string for older dates.
 * Accepts Date objects, ISO strings (dates cross postMessage as strings),
 * null, and undefined defensively.
 */
function formatRelative(value: Date | string | null | undefined): string {
  if (value == null) return "";
  const date = value instanceof Date ? value : new Date(value);
  if (isNaN(date.getTime())) return "";

  const diffMs = Date.now() - date.getTime();
  const diffSec = Math.floor(diffMs / 1000);
  if (diffSec < 60) return "just now";
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `${diffMin}m ago`;
  const diffHr = Math.floor(diffMin / 60);
  if (diffHr < 24) return `${diffHr}h ago`;
  const diffDay = Math.floor(diffHr / 24);
  if (diffDay < 7) return `${diffDay}d ago`;
  return date.toLocaleDateString();
}
