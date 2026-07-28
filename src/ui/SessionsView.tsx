import { useEffect, useState } from "react";
import type { SessionInfo } from "@earendil-works/pi-coding-agent";
import { PiRpcClient } from "../pi-rpc/client";
import { SessionTree } from "./SessionTree";
import type { SessionAction } from "./SessionTree";

export interface SessionsViewProps {
  client: PiRpcClient;
  /** Called after a successful new_session or switch_session so the parent can navigate to Chat. */
  onSwitched?: () => void;
}

export function SessionsView({ client, onSwitched }: SessionsViewProps) {
  const [sessions, setSessions] = useState<SessionInfo[]>([]);
  // Hydrate from the cached last session_switched so this component gets the
  // correct active path even when it mounts after the initial boot event.
  const [activeSessionPath, setActiveSessionPath] = useState<string | undefined>(
    () => client.getActiveSessionPath(),
  );
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  /** Unconditional refetch used by action handlers (no unmount guard needed — these
   *  are user-triggered, not background tasks). */
  async function refreshSessions() {
    try {
      const list = await client.listSessions<SessionInfo[]>();
      setSessions(list);
      setError(null);
    } catch (err) {
      setError(String(err));
    }
  }

  // Initial load — guarded against unmount to prevent stale state writes
  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    const load = async () => {
      try {
        const list = await client.listSessions<SessionInfo[]>();
        if (!cancelled) {
          setSessions(list);
          setError(null);
        }
      } catch (err) {
        if (!cancelled) setError(String(err));
      } finally {
        if (!cancelled) setLoading(false);
      }
    };
    void load();
    return () => { cancelled = true; };
  }, [client]);

  // Subscribe to session lifecycle events to keep the list fresh
  useEffect(() => {
    let cancelled = false;
    const load = async () => {
      try {
        const list = await client.listSessions<SessionInfo[]>();
        if (!cancelled) {
          setSessions(list);
          setError(null);
        }
      } catch (err) {
        if (!cancelled) setError(String(err));
      }
    };
    const unsubscribe = client.subscribe((event) => {
      if (event.type === "session_switched") {
        if (!cancelled) setActiveSessionPath(event.sessionPath);
        void load();
      } else if (event.type === "session_info_changed") {
        // Name changed on the current session — re-fetch to show updated name
        void load();
      }
    });
    return () => {
      cancelled = true;
      unsubscribe();
    };
  }, [client]);

  async function handleNewSession() {
    try {
      await client.newSession();
      onSwitched?.();
    } catch (err) {
      alert(String(err));
    }
  }

  async function handleSwitch(path: string) {
    try {
      await client.switchSession(path);
      onSwitched?.();
    } catch (err) {
      alert(String(err));
    }
  }

  async function handleAction(action: SessionAction, session: SessionInfo) {
    switch (action) {
      case "rename": {
        // NOTE: setSessionName operates on the currently active session.
        // SessionTree only enables this action for the active row.
        const newName = window.prompt("New session name:", session.name ?? "");
        if (newName === null) return; // cancelled
        const trimmed = newName.trim();
        if (!trimmed) return;
        try {
          await client.setSessionName(trimmed);
          await refreshSessions();
        } catch (err) {
          alert(String(err));
        }
        break;
      }

      case "fork": {
        // clone() calls fork-at-leaf on the active session (server handles leaf resolution).
        // NOTE: Same active-session limitation as rename — SessionTree disables this
        // for non-active rows.
        try {
          await client.clone();
          onSwitched?.();
        } catch (err) {
          alert(String(err));
        }
        break;
      }

      case "export": {
        try {
          const result = await client.exportSessionJsonl<string>();
          // On Android the share sheet is the feedback; no alert needed.
          // On desktop we fall back to writing under app_data_dir/exports/.
          if (result !== "shared") {
            alert(`Exported to: ${result}`);
          }
        } catch (err) {
          alert(String(err));
        }
        break;
      }

      case "delete": {
        const label =
          session.name ||
          (session.firstMessage ? session.firstMessage.slice(0, 40) : null) ||
          session.id.slice(0, 8);
        const confirmed = window.confirm(`Delete session "${label}"? This cannot be undone.`);
        if (!confirmed) return;
        try {
          await client.deleteSession(session.path);
          await refreshSessions();
        } catch (err) {
          const msg = String(err);
          if (msg.includes("Cannot delete the active session")) {
            // User is trying to delete the session they're currently viewing.
            // Create a new session first (which becomes active), then retry
            // the delete — the original session is now inactive and deletable.
            try {
              await client.newSession();
              await refreshSessions();
              await client.deleteSession(session.path);
              await refreshSessions();
            } catch (retryErr) {
              alert(String(retryErr));
            }
          } else {
            alert(msg);
          }
        }
        break;
      }
    }
  }

  return (
    <div className="sessions-view" style={{ display: "flex", flexDirection: "column", height: "100%" }}>
      <div
        className="sessions-toolbar"
        style={{ display: "flex", alignItems: "center", padding: "8px", borderBottom: "1px solid var(--border)" }}
      >
        <span style={{ flex: 1, fontWeight: "bold" }}>Sessions</span>
        <button
          className="new-session-btn"
          onClick={() => void handleNewSession()}
          style={{ padding: "6px 12px" }}
        >
          + New session
        </button>
      </div>

      {loading && <div className="sessions-loading" style={{ padding: "12px" }}>Loading sessions…</div>}
      {error && (
        <div className="sessions-error" style={{ padding: "12px", color: "var(--error)" }}>
          {error}
        </div>
      )}
      {!loading && !error && (
        <div style={{ flex: 1, overflowY: "auto" }}>
          <SessionTree
            sessions={sessions}
            activeSessionPath={activeSessionPath}
            onSwitch={(path) => void handleSwitch(path)}
            onAction={(action, session) => void handleAction(action, session)}
          />
        </div>
      )}
    </div>
  );
}
