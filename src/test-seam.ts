// Test seam — exposes credential helpers on window.__pidroidTest so the
// Android emulator suite can drive Stronghold reads/writes without parsing
// the Settings DOM. Imported conditionally from main.tsx; never included in
// production builds (PIDROID_TEST_SEAM is unset in production).
import "./types/global";
import { setCredential, getCredential, removeCredential } from "./lib/auth";

window.__pidroidTest = {
  setCredential,
  getCredential,
  removeCredential,
};
