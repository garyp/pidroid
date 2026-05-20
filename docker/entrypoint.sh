#!/usr/bin/env bash
# entrypoint.sh — container entrypoint for the WebDriver test image.
#
# Starts Xvfb on DISPLAY=:99 (headless virtual framebuffer), waits until the
# server accepts connections, then exec's the given command so the container's
# exit code matches the test runner's exit code.

set -euo pipefail

DISPLAY="${DISPLAY:-:99}"
XVFB_SCREEN="1280x800x24"

# ── Start Xvfb ────────────────────────────────────────────────────────────────

# Kill any leftover Xvfb lock files from a previous unclean exit.
LOCK_FILE="/tmp/.X${DISPLAY#:}-lock"
if [[ -f "$LOCK_FILE" ]]; then
  echo "[entrypoint] removing stale Xvfb lock: $LOCK_FILE"
  rm -f "$LOCK_FILE"
  rm -f "/tmp/.X11-unix/X${DISPLAY#:}" 2>/dev/null || true
fi

echo "[entrypoint] starting Xvfb on $DISPLAY (${XVFB_SCREEN})..."
Xvfb "$DISPLAY" -screen 0 "$XVFB_SCREEN" -ac +extension GLX +render -noreset &
XVFB_PID=$!

# Wait up to 10 s for Xvfb to become ready.
READY=0
for i in $(seq 1 20); do
  if xdpyinfo -display "$DISPLAY" >/dev/null 2>&1; then
    READY=1
    break
  fi
  sleep 0.5
done

if [[ "$READY" -ne 1 ]]; then
  echo "[entrypoint] ERROR: Xvfb did not become ready within 10 s." >&2
  kill "$XVFB_PID" 2>/dev/null || true
  exit 1
fi
echo "[entrypoint] Xvfb is ready."

# ── Verify WebKitWebDriver is present ─────────────────────────────────────────
if ! command -v WebKitWebDriver >/dev/null 2>&1; then
  echo "[entrypoint] ERROR: WebKitWebDriver not found in PATH." >&2
  echo "  The image should have webkit2gtk-driver installed." >&2
  kill "$XVFB_PID" 2>/dev/null || true
  exit 1
fi

# ── Exec the command ──────────────────────────────────────────────────────────
cleanup() {
  echo "[entrypoint] shutting down Xvfb (pid $XVFB_PID)"
  kill "$XVFB_PID" 2>/dev/null || true
}
trap cleanup EXIT

# ── Start a D-Bus session bus ──────────────────────────────────────────────────
# WebKit automation requires a working session bus so the remote-inspector
# protocol (webkit_web_context_set_automation_allowed + WEBKIT_INSPECTOR_SERVER)
# can register on D-Bus.  dbus-run-session creates a private session bus just
# for the lifetime of the command, sets DBUS_SESSION_BUS_ADDRESS, and exits
# when the command exits.
exec dbus-run-session -- "$@"
