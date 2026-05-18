import { useEffect, useState } from "react";
import type { PiRpcClient } from "../pi-rpc/client";

interface Props { client: PiRpcClient; }

export function CredentialFailureBanner({ client }: Props) {
  const [message, setMessage] = useState<string | null>(null);

  useEffect(() => {
    return client.onCredentialPersistFailed((m) => setMessage(m));
  }, [client]);

  if (!message) return null;
  return (
    <div role="alert" className="credential-failure-banner">
      <strong>Credentials not saved</strong>: {message}
      <button onClick={() => setMessage(null)} aria-label="Dismiss">×</button>
    </div>
  );
}
