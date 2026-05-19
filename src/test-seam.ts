// Test seam — exposes credential helpers on window.__pidroidTest so the
// Android emulator suite can drive Stronghold reads/writes without parsing
// the Settings DOM. Imported conditionally from main.tsx; never included in
// production builds (PIDROID_TEST_SEAM is unset in production).
//
// The Window.__pidroidTest type is declared in src/types/global.d.ts and
// picked up automatically by TypeScript; no runtime import needed.
//
// fireCredentialPersistFailed is a stub here; App.tsx overwrites it once the
// PiRpcClient is created so E2E tests can simulate worker events.
import { setCredential, getCredential, removeCredential } from "./lib/auth";

window.__pidroidTest = {
  setCredential,
  getCredential,
  removeCredential,
  fireCredentialPersistFailed: (_message: string) => {
    console.warn("[test-seam] fireCredentialPersistFailed called before client was ready");
  },
  sendBash: (_command: string, _opts?: { cwd?: string; env?: Record<string, string>; stdin?: string }) => {
    // Stub overwritten by App.tsx once PiRpcClient is constructed.
    return Promise.reject(new Error("[test-seam] sendBash called before PiRpcClient was ready"));
  },
};
