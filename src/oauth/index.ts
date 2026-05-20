/**
 * OAuth module entry point.
 *
 * Re-exports the public API used by App.tsx and SettingsView.tsx so import
 * paths stay stable if the internal module layout changes.
 */

export { buildGoogleAuthorizeUrl, cancelInFlightOAuth, hasInFlightOAuth } from "./google";
export {
  getGoogleSignInState,
  googleSignOut,
  handleOAuthCallback,
} from "./callback-handler";
