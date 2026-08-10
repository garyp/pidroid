import type { ExtensionAPI, ExtensionFactory } from "@earendil-works/pi-coding-agent";

/** What the user must decide for a gated tool call. `target` is the file path
 * (write/edit) or the full code (javascript) — see the handler below. */
export interface GateConfirmRequest {
  tool: string;
  target: string;
}

/**
 * The confirmation round-trip the host injects. It presents the request to the
 * user and resolves the 3-way decision. Injected (rather than done through the
 * extension API's `ctx.ui.select`) because PiDroid renders a custom
 * `gate_tool_call` ApprovalSheet whose structured layout and — critically —
 * scroll/collapse of arbitrary LLM-authored code are safety affordances a plain
 * select dialog (non-scrolling title) cannot provide. Keeping it a dep also
 * means this extension needs no `ui` capability. See `worker.ts` for the
 * implementation.
 */
export type GateConfirm = (request: GateConfirmRequest) => Promise<"once" | "session" | "deny">;

// "javascript" (javascript-tool) is gated for the same reason as "write"/"edit":
// arbitrary, LLM-authored code execution against the project sandbox requires
// explicit user approval. Single source of truth for "which tools need approval".
export const GATED_TOOLS = new Set(["write", "edit", "javascript"]);

/** The extension name the runtime registers this gate under. Shared so the
 * registration and the fail-closed check below can't drift. */
export const PERMISSION_GATE_NAME = "permission-gate";

/**
 * Fail-closed boot check. `loadExtensionsAsync` swallows a built-in's load throw
 * into its `errors` list (path `builtin://<name>`), which for this gate would
 * leave write/edit/javascript running UNGATED — and, for ordinary writes under
 * `"/"`, there is no Rust re-approval to catch it. So the worker must refuse to
 * build a session when the gate failed to load, rather than serve dangerous
 * tools without approval. Call right after `loadExtensionsAsync`.
 */
export function assertPermissionGateLoaded(errors: ReadonlyArray<{ path: string; error: string }>): void {
  const gateErr = errors.find((e) => e.path === `builtin://${PERMISSION_GATE_NAME}`);
  if (gateErr) {
    throw new Error(
      `${PERMISSION_GATE_NAME} failed to load — refusing to serve write/edit/javascript ungated: ${gateErr.error}`,
    );
  }
}

/**
 * Default extension that gates write/edit/javascript tool calls behind user
 * approval. Registers a `tool_call` handler — which fires before EVERY tool
 * executes (built-in, `customTools`, or another extension's) and can veto with
 * `{ block: true }` — so coverage follows `GATED_TOOLS` regardless of who
 * registered the tool. Blocking yields an `isError: true` tool result to the
 * LLM, identical to the previous throw-based `gate-tool-def.ts` wrapper.
 *
 * `sessionAllowed` lives in the factory closure, so an "allow for session" grant
 * is scoped to the AgentSession: it resets on /clear, session switch, and fork
 * (each rebuilds the extension runtime, re-running this factory), matching how
 * pi treats extension in-memory state (session-scoped — set up per
 * `session_start`, and pi's own gate examples hold allow-state in factory
 * closures). Declares no capabilities: `pi.on` needs none, and confirmation goes
 * through the injected `gateConfirm`, not `ctx.ui`.
 */
/**
 * Approve a gated tool call, FREEZING its input first, then return `undefined`
 * (no veto). pi performs no re-validation after `tool_call` mutations, and a
 * later-registered `tool_call` handler — e.g. a user-installed OPFS extension,
 * which registers after all built-ins and needs no capability for `pi.on` — can
 * mutate `event.input` in place. For ordinary writes under `"/"` this gate is
 * the ONLY consent boundary (no Rust re-approval; `classify_dangerous` only
 * covers `extensions/`/`exports/`), so an un-frozen approve would let a later
 * handler swap `path`/`file_path`/`command`/`code` and execute args the user
 * never saw (TOCTOU). Freezing makes any later mutation throw in strict mode,
 * which propagates out of `emitToolCall` and blocks the tool (fail-safe). A
 * shallow freeze suffices — the gated fields are all top-level.
 */
function allow(event: { input: unknown }): undefined {
  Object.freeze(event.input);
  return undefined;
}

export function permissionGateFactory(deps: { gateConfirm: GateConfirm }): ExtensionFactory {
  return (pi: ExtensionAPI): void => {
    const sessionAllowed = new Set<string>();
    pi.on("tool_call", async (event) => {
      if (!GATED_TOOLS.has(event.toolName)) return undefined;
      if (sessionAllowed.has(event.toolName)) return allow(event);

      // javascript tool calls have no path/file_path/command — the only
      // meaningful thing to show the user before they approve is the code
      // itself. The full code is passed through untruncated; the ApprovalSheet
      // keeps the dialog readable (scroll + collapse) without discarding any.
      const input = event.input as Record<string, unknown>;
      const target =
        event.toolName === "javascript" && typeof input.code === "string"
          ? input.code
          : String(input.path ?? input.file_path ?? input.command ?? "(no target)");

      const choice = await deps.gateConfirm({ tool: event.toolName, target });
      if (choice === "deny") {
        return { block: true, reason: `User denied ${event.toolName} for ${target}` };
      }
      if (choice === "session") sessionAllowed.add(event.toolName);
      return allow(event);
    });
  };
}
