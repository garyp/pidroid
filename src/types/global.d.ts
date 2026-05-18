declare global {
  interface Window {
    __pidroidTest?: {
      setCredential: (provider: string, key: string) => Promise<void>;
      getCredential: (provider: string) => Promise<string | null>;
      removeCredential: (provider: string) => Promise<void>;
      /** Fire a synthetic `credential_persist_failed` event on the active PiRpcClient. */
      fireCredentialPersistFailed: (message: string) => void;
    };
    /** Spy log populated by the E2E Tauri mock. Each entry records a Tauri invoke call. */
    __pidroidTauriCalls: Array<{ cmd: string; args: Record<string, unknown> }>;
  }
}
export {};
