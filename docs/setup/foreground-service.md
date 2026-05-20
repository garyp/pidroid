# Foreground service permission

PiDroid uses a foreground Android Service to keep the AI agent running
when the app is backgrounded. This requires the SYSTEM_ALERT_WINDOW
permission to attach a hidden WebView to WindowManager.

To grant:
1. Open Android Settings
2. Apps → pidroid → "Display over other apps"
3. Toggle on

Why this is intentional:
- This permission is the only supported way to host a WebView outside an
  Activity. Without it, agent sessions die when you background the app.
- The app is for users who want it. We don't target install-and-forget
  audiences who'd find the permission prompt confusing.
