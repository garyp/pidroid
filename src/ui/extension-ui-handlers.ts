import { invoke } from "@tauri-apps/api/core";
import type {
  ConfirmParams,
  GateToolCallDecision,
  GateToolCallParams,
  RequestPlatformApprovalParams,
} from "../pi-rpc/types";
import type { ApprovalSheetDecision } from "./ApprovalSheet";

export type UIResult =
  | { ok: true; value: unknown }
  | { ok: false; error: string };

/**
 * Handle the user's decision on a `request_platform_approval` sheet.
 *
 * If the user picked an Allow option, this calls `approval_grant` so the
 * Rust-side token transitions from pending to granted BEFORE the response
 * goes back to the agent worker; the agent's retry of the failing Tauri
 * command will then find a matching grant.
 */
export async function handlePlatformApproval(
  params: RequestPlatformApprovalParams,
  decision: ApprovalSheetDecision,
  invokeFn: typeof invoke = invoke,
): Promise<UIResult> {
  if (decision === "deny") {
    return { ok: false, error: "user denied approval" };
  }
  try {
    await invokeFn("approval_grant", { token: params.token, lifetime: decision });
    return { ok: true, value: { token: params.token, lifetime: decision } };
  } catch (err) {
    return { ok: false, error: String(err) };
  }
}

/**
 * Handle the user's decision on a `gate_tool_call` sheet.
 *
 * IMPORTANT: this MUST NOT call `approval_grant` — there is no Rust-side
 * token for a gate confirmation. The gate is pure JS-side UX from the
 * `permission-gate` extension; the decision is returned verbatim to the
 * agent worker, which converts it back to the gate's `"once"|"session"|"deny"`
 * triad.
 */
export function handleGateToolCall(
  _params: GateToolCallParams,
  decision: ApprovalSheetDecision,
): UIResult {
  const mapped: GateToolCallDecision =
    decision === "deny"
      ? "deny"
      : decision === "once"
      ? "allow_once"
      : "allow_session"; // "session" or "project" — gate has no project scope
  return { ok: true, value: { decision: mapped } };
}

/** Decision for the `confirm` dialog. */
export type ConfirmDecision = "confirm" | "cancel" | "timeout";

/**
 * Handle the outcome of a `confirm` dialog.
 * "confirm" is an explicit OK tap; "cancel" is an explicit Cancel tap;
 * "timeout" is auto-dismiss. All three resolve ok:true — the caller checks
 * `confirmed` to branch.
 */
export function handleConfirm(
  _params: ConfirmParams,
  decision: ConfirmDecision,
): UIResult {
  return { ok: true, value: { confirmed: decision === "confirm" } };
}
