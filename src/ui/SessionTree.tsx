import { useEffect, useState } from "react";
import type { SessionInfo } from "@earendil-works/pi-coding-agent";

/** Actions available on a session row (rename, fork, export, delete). */
export type SessionAction = "rename" | "fork" | "export" | "delete";

// ---------------------------------------------------------------------------
// Tree data model
// ---------------------------------------------------------------------------

export interface SessionTreeNode {
  session: SessionInfo;
  children: SessionTreeNode[];
}

/** Alias used in unit tests for readability. */
export type SessionTreeItem = SessionTreeNode;

/**
 * Build a forest (array of root nodes) from a flat SessionInfo list.
 * Sessions without a parentSessionPath, or whose parent is not in the list,
 * become roots. Orphaned children are logged and treated as roots ("fail fast,
 * fail clear" for unknown parents, but not a crash-worthy condition for a
 * display-only tree).
 *
 * Each level is sorted by `modified` date descending (most-recent first).
 */
export function buildSessionTree(sessions: SessionInfo[]): SessionTreeNode[] {
  const byPath = new Map<string, SessionTreeNode>();
  for (const s of sessions) {
    byPath.set(s.path, { session: s, children: [] });
  }

  const roots: SessionTreeNode[] = [];
  for (const node of byPath.values()) {
    const parentPath = node.session.parentSessionPath;
    if (parentPath != null && parentPath !== "") {
      if (byPath.has(parentPath)) {
        byPath.get(parentPath)!.children.push(node);
      } else {
        // Parent not in the list — treat as a root rather than crashing.
        console.warn(
          `[SessionTree] session "${node.session.id}" references unknown parent "${parentPath}" — treating as root`,
        );
        roots.push(node);
      }
    } else {
      roots.push(node);
    }
  }

  function sortNodes(nodes: SessionTreeNode[]): void {
    nodes.sort((a, b) => {
      const ta =
        a.session.modified instanceof Date
          ? a.session.modified.getTime()
          : new Date(a.session.modified).getTime();
      const tb =
        b.session.modified instanceof Date
          ? b.session.modified.getTime()
          : new Date(b.session.modified).getTime();
      return tb - ta;
    });
    for (const node of nodes) sortNodes(node.children);
  }
  sortNodes(roots);

  return roots;
}

// ---------------------------------------------------------------------------
// Component props
// ---------------------------------------------------------------------------

export interface SessionTreeProps {
  sessions: SessionInfo[];
  activeSessionPath?: string;
  onSwitch: (path: string) => void;
  onAction: (action: SessionAction, session: SessionInfo) => void;
}

interface TreeNodeProps {
  node: SessionTreeNode;
  depth: number;
  activeSessionPath?: string;
  openMenuPath: string | null;
  onMenuOpen: (path: string | null) => void;
  onSwitch: (path: string) => void;
  onAction: (action: SessionAction, session: SessionInfo) => void;
}

// ---------------------------------------------------------------------------
// Depth cap
// ---------------------------------------------------------------------------

const MAX_DEPTH = 8;

// ---------------------------------------------------------------------------
// Single tree node row
// ---------------------------------------------------------------------------

function TreeNodeRow({
  node,
  depth,
  activeSessionPath,
  openMenuPath,
  onMenuOpen,
  onSwitch,
  onAction,
}: TreeNodeProps) {
  const [expanded, setExpanded] = useState(true);

  const session = node.session;
  const isActive = session.path === activeSessionPath;
  const hasChildren = node.children.length > 0;

  // Clamp display depth so runaway nesting doesn't break the layout.
  const displayDepth = Math.min(depth, MAX_DEPTH);
  const paddingLeft = 4 + displayDepth * 16;

  // Sessions get a real stored name from their first message (see the
  // prompt handler's auto-title in pi-rpc-server.ts). This is only a
  // fallback for sessions created before that feature existed — no
  // derive-on-read logic here, just "(untitled)" like the Chat header.
  const label = session.name || "(untitled)";

  const menuOpen = openMenuPath === session.path;

  return (
    <>
      <li
        className={`session-row${isActive ? " active" : ""}`}
        data-active={isActive ? "true" : "false"}
        data-depth={depth}
        style={{
          display: "flex",
          alignItems: "center",
          padding: "8px 4px",
          paddingLeft: `${paddingLeft}px`,
          borderBottom: "1px solid var(--border)",
        }}
      >
        {/* Expand/collapse chevron — 32px tap target on mobile */}
        <span
          role={hasChildren ? "button" : undefined}
          aria-label={hasChildren ? (expanded ? "Collapse" : "Expand") : undefined}
          style={{
            display: "inline-flex",
            alignItems: "center",
            justifyContent: "center",
            width: "32px",
            minWidth: "32px",
            height: "32px",
            cursor: hasChildren ? "pointer" : "default",
            opacity: hasChildren ? 1 : 0,
            userSelect: "none",
            flexShrink: 0,
          }}
          onClick={() => {
            if (hasChildren) setExpanded((v) => !v);
          }}
          aria-hidden={!hasChildren}
        >
          {hasChildren ? (expanded ? "▾" : "▸") : ""}
        </span>

        {/* Label button — switches to session */}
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
        </button>

        {/* Three-dot menu */}
        <div style={{ position: "relative" }}>
          <button
            className="session-menu-btn"
            aria-label="Session actions"
            aria-haspopup="menu"
            aria-expanded={menuOpen}
            style={{
              background: "none",
              border: "none",
              cursor: "pointer",
              padding: "4px 8px",
            }}
            onClick={(e) => {
              e.stopPropagation();
              onMenuOpen(menuOpen ? null : session.path);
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
              {/* Rename — only active session */}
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
                    onMenuOpen(null);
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
                    onMenuOpen(null);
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
                    onMenuOpen(null);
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
                    onMenuOpen(null);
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

      {/* Recurse for children */}
      {expanded &&
        hasChildren &&
        node.children.map((child) => (
          <TreeNodeRow
            key={child.session.path}
            node={child}
            depth={depth + 1}
            activeSessionPath={activeSessionPath}
            openMenuPath={openMenuPath}
            onMenuOpen={onMenuOpen}
            onSwitch={onSwitch}
            onAction={onAction}
          />
        ))}
    </>
  );
}

// ---------------------------------------------------------------------------
// SessionTree root
// ---------------------------------------------------------------------------

/**
 * Renders a session list as a tree based on `parentSessionPath` relationships.
 * Drop-in replacement for SessionList — same props, same CSS class names.
 */
export function SessionTree({
  sessions,
  activeSessionPath,
  onSwitch,
  onAction,
}: SessionTreeProps) {
  // openMenuPath is hoisted here so only one menu is open at a time and the
  // click-outside / Escape dismiss handlers can be wired at the top level.
  const [openMenuPath, setOpenMenuPath] = useState<string | null>(null);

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

  const roots = buildSessionTree(sessions);

  return (
    <ul
      className="session-list session-tree"
      style={{ listStyle: "none", padding: 0, margin: 0 }}
    >
      {roots.map((root) => (
        <TreeNodeRow
          key={root.session.path}
          node={root}
          depth={0}
          activeSessionPath={activeSessionPath}
          openMenuPath={openMenuPath}
          onMenuOpen={setOpenMenuPath}
          onSwitch={onSwitch}
          onAction={onAction}
        />
      ))}
    </ul>
  );
}
