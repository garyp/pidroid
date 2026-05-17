import { useState } from "react";

export type ApprovalLifetime = "once" | "session" | "project";
export type ApprovalSheetDecision = ApprovalLifetime | "deny";

interface Props {
  /** Title shown at top of sheet — e.g. "Permission required" or "Approve tool call". */
  title: string;
  /** Free-form sentence describing what's being approved. */
  description: string;
  /** Stable identifier for the action (e.g. "write_extensions" or tool name). */
  action: string;
  /** Path / URL / command / etc. */
  target: string;
  /** Hide the "Always for this project" button when the caller doesn't support it. */
  hideProject?: boolean;
  onDecide: (decision: ApprovalSheetDecision) => void;
}

export function ApprovalSheet({ title, description, action, target, hideProject, onDecide }: Props) {
  const [busy, setBusy] = useState(false);
  function decide(d: ApprovalSheetDecision) {
    setBusy(true);
    onDecide(d);
  }
  return (
    <div className="approval-sheet" role="dialog" aria-modal="true">
      <h3>{title}</h3>
      <p className="approval-description">{description}</p>
      <dl className="approval-detail">
        <dt>Action</dt><dd>{action}</dd>
        <dt>Target</dt><dd>{target}</dd>
      </dl>
      <div className="approval-buttons">
        <button disabled={busy} onClick={() => decide("once")}>Allow once</button>
        <button disabled={busy} onClick={() => decide("session")}>Always for this session</button>
        {!hideProject && (
          <button disabled={busy} onClick={() => decide("project")}>Always for this project</button>
        )}
        <button disabled={busy} className="deny" onClick={() => decide("deny")}>Deny</button>
      </div>
    </div>
  );
}
