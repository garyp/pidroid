import { useEffect, useState } from "react";
import type { SessionInfo } from "@earendil-works/pi-coding-agent";
import { PiRpcClient } from "../pi-rpc/client";
import { SessionList } from "./SessionList";
import type { SessionAction } from "./SessionList";

export interface SessionsViewProps {
  client: PiRpcClient;
  /** Called after a successful new_session or switch_session so the parent can navigate to Chat. */
  onSwitched?: () => void;
}

export function SessionsView({ client, onSwitched }: SessionsViewProps) {
  const [sessions, setSessions] = useState<SessionInfo[]>([]);
  const [activeSessionPath, setActiveSessionPath] = useState<string | undefined>(undefined);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  /** Fetch the full session list from the worker. */
  async function loadSessions() {
    try {
      const list = await client.listSessions<SessionInfo[]>();
      setSessions(list);
      setError(null);
    } catch (err) {
      setError(String(err));
    }
  }

  // Initial load
  useEffect(() => {
    setLoading(true);
    void loadSessions().finally(() => setLoading(false));
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [client]);

  // Subscribe to session lifecycle events to keep the list fresh
  useEffect(() => {
    return client.subscribe((event) => {
      if (event.type === "session_switched") {
        setActiveSessionPath(event.sessionPath);
        void loadSessions();
      } else if (event.type === "session_info_changed") {
        // Name changed on the current session — re-fetch to show updated name
        void loadSessions();
      }
    });
  // eslint-disable-next-line react-hooks/exhaustive-deps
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
        // The SessionList only enables this action for the active row (see SessionList.tsx).
        const newName = window.prompt("New session name:", session.name ?? "");
        if (newName === null) return; // cancelled
        const trimmed = newName.trim();
        if (!trimmed) return;
        try {
          await client.setSessionName(trimmed);
          await loadSessions();
        } catch (err) {
          alert(String(err));
        }
        break;
      }

      case "fork": {
        // clone() calls fork-at-leaf on the active session (server handles leaf resolution).
        // NOTE: Same active-session limitation as rename — the SessionList disables this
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
        const defaultPath = `/exports/${session.id}-${Date.now()}.jsonl`;
        const outputPath = window.prompt("Export output path:", defaultPath);
        if (outputPath === null) return; // cancelled
        try {
          const writtenPath = await client.exportSessionJsonl<string>(outputPath.trim() || defaultPath);
          alert(`Exported to: ${writtenPath}`);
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
          await loadSessions();
        } catch (err) {
          // The server refuses to delete the active session — surface the error.
          alert(String(err));
        }
        break;
      }
    }
  }

  return (
    <div className="sessions-view" style={{ display: "flex", flexDirection: "column", height: "100%" }}>
      <div
        className="sessions-toolbar"
        style={{ display: "flex", alignItems: "center", padding: "8px", borderBottom: "1px solid #ddd" }}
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
        <div className="sessions-error" style={{ padding: "12px", color: "#c00" }}>
          {error}
        </div>
      )}
      {!loading && !error && (
        <div style={{ flex: 1, overflowY: "auto" }}>
          <SessionList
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
