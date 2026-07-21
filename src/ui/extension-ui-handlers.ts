import { invoke } from "@tauri-apps/api/core";
import type {
  ConfirmParams,
  EditorParams,
  GateToolCallDecision,
  GateToolCallParams,
  InputParams,
  NotifyParams,
  OAuthInteractionParams,
  OpenUrlParams,
  RequestPlatformApprovalParams,
  SelectParams,
  SetEditorComponentParams,
  SetEditorTextParams,
  SetFooterParams,
  SetStatusParams,
  SetTitleParams,
  SetWidgetParams,
  SetWorkingMessageParams,
} from "../pi-rpc/types";
import { armManualCodeCapture } from "../lib/oauth-interaction-bridge";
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

/** Decision for the `input` bottom sheet. */
export type InputDecision =
  | { type: "submit"; text: string }
  | { type: "cancel" }
  | { type: "timeout" };

/**
 * Handle the outcome of an `input` bottom sheet.
 * "submit" resolves with the entered text; "cancel" and "timeout" resolve
 * with an error string so the extension can handle gracefully.
 */
export function handleInput(_params: InputParams, decision: InputDecision): UIResult {
  if (decision.type === "submit") return { ok: true, value: { text: decision.text } };
  if (decision.type === "timeout") return { ok: false, error: "timeout" };
  return { ok: false, error: "cancelled" };
}

/**
 * Handle a `notify` toast.
 * notify is fire-and-forget: resolve immediately so the agent isn't blocked.
 * The caller is responsible for queueing the toast in the UI.
 */
export function handleNotify(_params: NotifyParams): UIResult {
  return { ok: true, value: null };
}

/**
 * Handle an `open_url` request: invoke the Rust `open_url` command which
 * opens the URL in the device's default browser (https-only, enforced in Rust).
 */
export async function handleOpenUrl(
  params: OpenUrlParams,
  invokeFn: typeof invoke = invoke,
): Promise<UIResult> {
  try {
    await invokeFn("open_url", { url: params.url });
    return { ok: true, value: null };
  } catch (err) {
    return { ok: false, error: String(err) };
  }
}

/**
 * Handle an `oauth_interaction` UI-request — the main-thread side of pi's
 * `AuthInteraction` (see `src/agent/auth-interaction.ts`), driven during
 * `ModelRuntime.login(provider, "oauth", ...)`.
 *
 * `auth_url`: opens the IdP's authorization page via the OAuth-specific
 * `oauth_open_url` Rust command (https-only; distinct from the generic
 * `open_url` command `handleOpenUrl` uses above — see SettingsView.tsx's
 * existing Google sign-in for the same call site pattern).
 *
 * `manual_code`: arms PiDroid's EXISTING `pidroid://oauth-callback` deep-link
 * capture (via `armManualCodeCapture()`) rather than showing an input dialog —
 * on Android the redirect is expected to auto-capture via the deep link.
 * Resolves with `{ code: <the full callback URL> }` once a deep link arrives;
 * the worker-side Anthropic flow (`src/oauth/anthropic-flow.ts`) parses
 * `code`/`state` out of it and performs its own CSRF check (see
 * `src/lib/oauth-interaction-bridge.ts`'s doc comment for why the full URL,
 * not just the bare code, must be forwarded). If the capture is cancelled
 * instead (user abandoned the browser and `cancelManualCodeCapture()` was
 * called — see that function's doc comment for the reachable triggers),
 * resolves with `{ cancelled: true }`, which `createPiDroidAuthInteraction`'s
 * `prompt()` is wired to reject on — this is what prevents `login_provider`
 * from hanging forever on an abandoned login.
 *
 * Other `kind`s (`info`, `device_code`, `progress`, `text`, `secret`,
 * `select`) are not used by any flow registered today — "Sign in with Claude"
 * (Task 6) is the only caller — so they fall through to the unsupported-method
 * error, matching ExtensionUIHost's `default` case for unknown methods.
 */
export async function handleOAuthInteraction(
  params: OAuthInteractionParams,
  invokeFn: typeof invoke = invoke,
): Promise<UIResult> {
  switch (params.kind) {
    case "auth_url": {
      try {
        await invokeFn("oauth_open_url", { url: params.url });
        return { ok: true, value: null };
      } catch (err) {
        return { ok: false, error: String(err) };
      }
    }
    case "manual_code": {
      // armManualCodeCapture() never rejects — cancellation resolves `null`,
      // which becomes `{ cancelled: true }` on the wire (see its doc comment).
      const url = await armManualCodeCapture();
      if (url === null) {
        return { ok: true, value: { cancelled: true } };
      }
      return { ok: true, value: { code: url } };
    }
    default:
      return { ok: false, error: `unsupported oauth_interaction kind: ${params.kind}` };
  }
}

/** Decision for the `confirm` dialog. */
export type ConfirmDecision = "confirm" | "cancel" | "timeout";

/** Decision for the `select` bottom sheet. */
export type SelectDecision =
  | { type: "pick"; index: number }
  | { type: "dismiss" }
  | { type: "timeout" };

/**
 * Handle the outcome of a `select` bottom sheet.
 * "pick" resolves with the chosen index and label; "dismiss" and "timeout"
 * resolve with an error string so the extension can handle gracefully.
 */
export function handleSelect(params: SelectParams, decision: SelectDecision): UIResult {
  if (decision.type === "pick") {
    return { ok: true, value: { index: decision.index, label: params.options[decision.index] } };
  }
  if (decision.type === "timeout") {
    return { ok: false, error: "timeout" };
  }
  return { ok: false, error: "dismissed" };
}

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

/** Decision for the `editor` full-screen overlay. */
export type EditorDecision =
  | { type: "save"; text: string }
  | { type: "cancel" };

/**
 * Handle the outcome of the `editor` full-screen overlay.
 * "save" resolves with the edited text; "cancel" resolves with an error
 * string so the extension can handle gracefully.
 */
export function handleEditor(_params: EditorParams, decision: EditorDecision): UIResult {
  if (decision.type === "save") return { ok: true, value: { text: decision.text } };
  return { ok: false, error: "cancelled" };
}

/**
 * Handle a `setTitle` request — fire-and-mutate.
 * The actual DOM mutation happens in ExtensionUIHost via the onSetTitle callback
 * it receives from App-level state. This function only signals success.
 */
export function handleSetTitle(_params: SetTitleParams): UIResult {
  return { ok: true, value: null };
}

/**
 * Handle a `setWorkingMessage` request — fire-and-mutate.
 * The actual DOM mutation happens in ExtensionUIHost via the onSetWorkingMessage
 * callback it receives from App-level state. This function only signals success.
 */
export function handleSetWorkingMessage(_params: SetWorkingMessageParams): UIResult {
  return { ok: true, value: null };
}

/**
 * Handle a `setStatus` request — fire-and-mutate.
 * Adds/updates/removes a single Footer line-3 entry by stable key.
 * The actual DOM mutation happens in ExtensionUIHost via the onSetStatus callback.
 */
export function handleSetStatus(_params: SetStatusParams): UIResult {
  return { ok: true, value: null };
}

/**
 * Handle a `setFooter` request — fire-and-mutate.
 * Replaces ALL Footer line-3 entries at once.
 * The actual DOM mutation happens in ExtensionUIHost via the onSetFooter callback.
 */
export function handleSetFooter(_params: SetFooterParams): UIResult {
  return { ok: true, value: null };
}

/**
 * Handle a `setWidget` request — fire-and-mutate.
 * Adds, updates, or removes a keyed widget panel above or below the Editor.
 * The actual DOM mutation happens in ExtensionUIHost via the onSetWidget callback.
 */
export function handleSetWidget(_params: SetWidgetParams): UIResult {
  return { ok: true, value: null };
}

/**
 * Handle a `setEditorText` request — fire-and-mutate.
 * Programmatically sets the editor textarea content via EditorApi.setText().
 * The actual mutation happens in ExtensionUIHost via the onSetEditorText callback.
 */
export function handleSetEditorText(_params: SetEditorTextParams): UIResult {
  return { ok: true, value: null };
}

/**
 * Handle a `setEditorComponent` request — stub.
 * When `source` is non-null, returns an error because evaluating untrusted CJS
 * source requires Phase 8 Editor render-prop support (deferred).
 * When `source` is null, resolves ok (restores the standard editor — no-op
 * since the custom component was never set).
 *
 * TODO: when Phase 8 exposes a render-prop API on Editor, implement the real
 * setEditorComponent by evaluating `source` via `new Function` and passing
 * the result to the editor's `customComponent` prop.
 */
export function handleSetEditorComponent(params: SetEditorComponentParams): UIResult {
  if (params.source !== null) {
    console.warn("[pidroid] setEditorComponent: not yet supported — Phase 8 Editor render-prop required");
    return { ok: false, error: "setEditorComponent not yet supported" };
  }
  return { ok: true, value: null };
}
