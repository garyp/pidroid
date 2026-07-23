import { useEffect, useRef, useState } from "react";
import type { PiRpcClient } from "../pi-rpc/client";
import type {
  ConfirmParams,
  EditorParams,
  ExtensionUIMethod,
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
import { ApprovalSheet } from "./ApprovalSheet";
import { ConfirmDialog } from "./ConfirmDialog";
import { EditorOverlay } from "./EditorOverlay";
import { InputSheet } from "./InputSheet";
import { SelectSheet } from "./SelectSheet";
import { ToastStack, type ToastEntry } from "./Toast";
import {
  handleConfirm,
  handleEditor,
  handleGateToolCall,
  handleInput,
  handleNotify,
  handleOAuthInteraction,
  handleOpenUrl,
  handlePlatformApproval,
  handleSelect,
  handleSetEditorComponent,
  handleSetEditorText,
  handleSetFooter,
  handleSetStatus,
  handleSetTitle,
  handleSetWidget,
  handleSetWorkingMessage,
  type ConfirmDecision,
  type EditorDecision,
  type InputDecision,
  type SelectDecision,
  type UIResult,
} from "./extension-ui-handlers";

type Pending = {
  uid: number;
  method: ExtensionUIMethod;
  params: unknown;
  resolve: (value: UIResult) => void;
};

interface ExtensionUIHostProps {
  client: PiRpcClient;
  /** Called when an extension sets a custom Header title (null = reset to session name). */
  onSetTitle: (title: string | null) => void;
  /** Called when an extension sets a custom WorkingIndicator message (null = restore default). */
  onSetWorkingMessage: (message: string | null) => void;
  /** Called when an extension adds/updates/removes a single Footer line-3 entry by key. */
  onSetStatus: (key: string, text: string | null) => void;
  /** Called when an extension replaces ALL Footer line-3 entries at once. */
  onSetFooter: (entries: Array<{ key: string; text: string }>) => void;
  /** Called when an extension adds, updates, or removes a keyed widget panel. */
  onSetWidget: (key: string, lines: string[] | null, placement: "above" | "below") => void;
  /** Called when an extension programmatically sets the editor textarea content. */
  onSetEditorText: (text: string) => void;
}

export function ExtensionUIHost({ client, onSetTitle, onSetWorkingMessage, onSetStatus, onSetFooter, onSetWidget, onSetEditorText }: ExtensionUIHostProps) {
  const [queue, setQueue] = useState<Pending[]>([]);
  const [toasts, setToasts] = useState<ToastEntry[]>([]);
  // Monotonically increasing counter for assigning unique IDs to queued items.
  // Used as React keys so blocking modals (ConfirmDialog, SelectSheet, etc.) are
  // unmounted and remounted between consecutive queue items — preventing stale
  // component state (e.g. `busy=true`) from carrying over to the next request.
  const uidRef = useRef(0);
  // Track which fire-and-forget items (notify, open_url) have already been
  // dispatched so re-renders in React strict mode don't double-fire them.
  const dispatchedRef = useRef(new Set<Pending>());

  useEffect(() => {
    client.setExtensionUIHandler(
      (method, params) =>
        new Promise((resolve) => {
          const uid = ++uidRef.current;
          setQueue((prev) => [...prev, { uid, method, params, resolve }]);
        }),
    );
    return () => client.setExtensionUIHandler(null);
  }, [client]);

  function dismissToast(id: string) {
    setToasts((prev) => prev.filter((t) => t.id !== id));
  }

  // When the queue is empty, still render toasts if any are present.
  if (queue.length === 0) {
    return toasts.length > 0 ? <ToastStack toasts={toasts} onDismiss={dismissToast} /> : null;
  }

  const head = queue[0];

  function pop(result: UIResult) {
    head.resolve(result);
    setQueue((prev) => prev.slice(1));
  }

  switch (head.method) {
    case "request_platform_approval": {
      const params = head.params as RequestPlatformApprovalParams;
      return (
        <ApprovalSheet
          key={head.uid}
          title="Permission required"
          description={params.description}
          action={params.action}
          target={params.target}
          capabilities={params.capabilities}
          onDecide={async (decision) => pop(await handlePlatformApproval(params, decision))}
        />
      );
    }
    case "gate_tool_call": {
      const params = head.params as GateToolCallParams;
      return (
        <ApprovalSheet
          key={head.uid}
          title="Approve tool call"
          description={params.description}
          action={params.tool}
          target={params.target}
          hideProject
          onDecide={(decision) => pop(handleGateToolCall(params, decision))}
        />
      );
    }
    case "confirm": {
      const params = head.params as ConfirmParams;
      return (
        <ConfirmDialog
          key={head.uid}
          params={params}
          onDecide={(decision: ConfirmDecision) => pop(handleConfirm(params, decision))}
        />
      );
    }
    case "select": {
      const params = head.params as SelectParams;
      return (
        <SelectSheet
          key={head.uid}
          params={params}
          onDecide={(decision: SelectDecision) => pop(handleSelect(params, decision))}
        />
      );
    }
    case "input": {
      const params = head.params as InputParams;
      return (
        <>
          <ToastStack toasts={toasts} onDismiss={dismissToast} />
          <InputSheet
            key={head.uid}
            params={params}
            onDecide={(decision: InputDecision) => pop(handleInput(params, decision))}
          />
        </>
      );
    }
    case "notify": {
      const params = head.params as NotifyParams;
      // Fire-and-forget: resolve immediately and queue the toast for display.
      // Guard with dispatchedRef so React strict-mode double-render doesn't
      // add two toasts or call pop() twice.
      if (!dispatchedRef.current.has(head)) {
        dispatchedRef.current.add(head);
        const result = handleNotify(params);
        const toastId = `toast-${Date.now()}-${Math.random().toString(36).slice(2)}`;
        // Use a microtask so React can flush pop() before re-rendering,
        // allowing the queue to advance properly.
        Promise.resolve().then(() => {
          setToasts((prev) => [...prev, { id: toastId, params }]);
          pop(result);
        });
      }
      return <ToastStack toasts={toasts} onDismiss={dismissToast} />;
    }
    case "open_url": {
      const params = head.params as OpenUrlParams;
      // Non-interactive: invoke the Rust command and resolve without any UI.
      // Guard with dispatchedRef so strict-mode double-render doesn't invoke twice.
      if (!dispatchedRef.current.has(head)) {
        dispatchedRef.current.add(head);
        Promise.resolve().then(async () => {
          pop(await handleOpenUrl(params));
        });
      }
      return <ToastStack toasts={toasts} onDismiss={dismissToast} />;
    }
    case "oauth_interaction": {
      const params = head.params as OAuthInteractionParams;
      // Non-interactive: `auth_url` opens the browser via Rust; `manual_code`
      // arms the existing deep-link capture (see extension-ui-handlers.ts).
      // Neither renders a dialog here — "Sign in with Claude" (Task 6) owns
      // the visible sign-in UI. Guard with dispatchedRef so strict-mode
      // double-render doesn't dispatch twice.
      if (!dispatchedRef.current.has(head)) {
        dispatchedRef.current.add(head);
        Promise.resolve().then(async () => {
          pop(await handleOAuthInteraction(params));
        });
      }
      return <ToastStack toasts={toasts} onDismiss={dismissToast} />;
    }
    case "editor": {
      const params = head.params as EditorParams;
      return (
        <>
          <ToastStack toasts={toasts} onDismiss={dismissToast} />
          <EditorOverlay
            key={head.uid}
            params={params}
            onDecide={(decision: EditorDecision) => pop(handleEditor(params, decision))}
          />
        </>
      );
    }
    case "setTitle": {
      const params = head.params as SetTitleParams;
      // Fire-and-mutate: update parent state then resolve immediately.
      if (!dispatchedRef.current.has(head)) {
        dispatchedRef.current.add(head);
        Promise.resolve().then(() => {
          onSetTitle(params.title);
          pop(handleSetTitle(params));
        });
      }
      return <ToastStack toasts={toasts} onDismiss={dismissToast} />;
    }
    case "setWorkingMessage": {
      const params = head.params as SetWorkingMessageParams;
      if (!dispatchedRef.current.has(head)) {
        dispatchedRef.current.add(head);
        Promise.resolve().then(() => {
          onSetWorkingMessage(params.message);
          pop(handleSetWorkingMessage(params));
        });
      }
      return <ToastStack toasts={toasts} onDismiss={dismissToast} />;
    }
    case "setStatus": {
      const params = head.params as SetStatusParams;
      if (!dispatchedRef.current.has(head)) {
        dispatchedRef.current.add(head);
        Promise.resolve().then(() => {
          onSetStatus(params.key, params.text);
          pop(handleSetStatus(params));
        });
      }
      return <ToastStack toasts={toasts} onDismiss={dismissToast} />;
    }
    case "setFooter": {
      const params = head.params as SetFooterParams;
      if (!dispatchedRef.current.has(head)) {
        dispatchedRef.current.add(head);
        Promise.resolve().then(() => {
          onSetFooter(params.entries);
          pop(handleSetFooter(params));
        });
      }
      return <ToastStack toasts={toasts} onDismiss={dismissToast} />;
    }
    case "setWidget": {
      const params = head.params as SetWidgetParams;
      if (!dispatchedRef.current.has(head)) {
        dispatchedRef.current.add(head);
        Promise.resolve().then(() => {
          onSetWidget(params.key, params.lines, params.placement);
          pop(handleSetWidget(params));
        });
      }
      return <ToastStack toasts={toasts} onDismiss={dismissToast} />;
    }
    case "setEditorText": {
      const params = head.params as SetEditorTextParams;
      if (!dispatchedRef.current.has(head)) {
        dispatchedRef.current.add(head);
        Promise.resolve().then(() => {
          onSetEditorText(params.text);
          pop(handleSetEditorText(params));
        });
      }
      return <ToastStack toasts={toasts} onDismiss={dismissToast} />;
    }
    case "setEditorComponent": {
      const params = head.params as SetEditorComponentParams;
      if (!dispatchedRef.current.has(head)) {
        dispatchedRef.current.add(head);
        Promise.resolve().then(() => {
          pop(handleSetEditorComponent(params));
        });
      }
      return <ToastStack toasts={toasts} onDismiss={dismissToast} />;
    }
    default:
      // Unknown method — reply with error so the agent isn't blocked.
      pop({ ok: false, error: `unsupported extension_ui method: ${head.method}` });
      return null;
  }
}
