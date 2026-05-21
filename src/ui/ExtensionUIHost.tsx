import { useEffect, useState } from "react";
import type { PiRpcClient } from "../pi-rpc/client";
import type {
  ConfirmParams,
  ExtensionUIMethod,
  GateToolCallParams,
  RequestPlatformApprovalParams,
  SelectParams,
} from "../pi-rpc/types";
import { ApprovalSheet } from "./ApprovalSheet";
import { ConfirmDialog } from "./ConfirmDialog";
import { SelectSheet } from "./SelectSheet";
import {
  handleConfirm,
  handleGateToolCall,
  handlePlatformApproval,
  handleSelect,
  type ConfirmDecision,
  type SelectDecision,
  type UIResult,
} from "./extension-ui-handlers";

type Pending = {
  method: ExtensionUIMethod;
  params: unknown;
  resolve: (value: UIResult) => void;
};

export function ExtensionUIHost({ client }: { client: PiRpcClient }) {
  const [queue, setQueue] = useState<Pending[]>([]);

  useEffect(() => {
    client.setExtensionUIHandler(
      (method, params) =>
        new Promise((resolve) => {
          setQueue((prev) => [...prev, { method, params, resolve }]);
        }),
    );
    return () => client.setExtensionUIHandler(null);
  }, [client]);

  if (queue.length === 0) return null;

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
          title="Permission required"
          description={params.description}
          action={params.action}
          target={params.target}
          onDecide={async (decision) => pop(await handlePlatformApproval(params, decision))}
        />
      );
    }
    case "gate_tool_call": {
      const params = head.params as GateToolCallParams;
      return (
        <ApprovalSheet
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
          params={params}
          onDecide={(decision: ConfirmDecision) => pop(handleConfirm(params, decision))}
        />
      );
    }
    case "select": {
      const params = head.params as SelectParams;
      return (
        <SelectSheet
          params={params}
          onDecide={(decision: SelectDecision) => pop(handleSelect(params, decision))}
        />
      );
    }
    default:
      // Unknown method — reply with error so the agent isn't blocked.
      pop({ ok: false, error: `unsupported extension_ui method: ${head.method}` });
      return null;
  }
}
