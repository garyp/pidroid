declare global {
  interface Window {
    __pidroidTest?: {
      setCredential: (provider: string, key: string) => Promise<void>;
      getCredential: (provider: string) => Promise<string | null>;
      removeCredential: (provider: string) => Promise<void>;
      /** Fire a synthetic `credential_persist_failed` event on the active PiRpcClient. */
      fireCredentialPersistFailed: (message: string) => void;
      /** Fire a synthetic `extension_error` event on the active PiRpcClient. */
      fireExtensionError: (source: string, message: string) => void;
      /**
       * Run a bash command through the Pi RPC bash command.
       * Only available after the PiRpcClient is wired up in App.tsx.
       * Returns stdout (combined with stderr), exitCode, and runId.
       */
      sendBash: (
        command: string,
        opts?: { cwd?: string; env?: Record<string, string>; stdin?: string },
      ) => Promise<{ stdout: string; stderr: string; exitCode: number | null; runId: string }>;
      /**
       * Write a UTF-8 string to an OPFS virtual path before the worker boots.
       * `parts` is the path split on "/" (no leading slash, no empty strings).
       * Example: ["resources", "extensions", "my-ext.js"]
       * Creates parent directories recursively.
       */
      writeOPFS: (parts: string[], content: string) => Promise<void>;
      /**
       * Get the list of available slash commands via Pi RPC (built-ins + skills
       * + extension commands). Only available after the PiRpcClient is wired up
       * in App.tsx.
       */
      getCommands: () => Promise<{ name: string; description?: string; source: string }[]>;
      /**
       * Recursively remove every entry from the OPFS root so each test starts
       * from a clean slate. Throws if any removal fails (fail fast).
       */
      clearOPFS: () => Promise<void>;
    };
    /** Spy log populated by the E2E Tauri mock. Each entry records a Tauri invoke call. */
    __pidroidTauriCalls: Array<{ cmd: string; args: Record<string, unknown> }>;
  }
}
export {};
