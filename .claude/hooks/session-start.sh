#!/bin/bash
set -euo pipefail

# Only run in Claude Code remote (web) environments.
if [ "${CLAUDE_CODE_REMOTE:-}" != "true" ]; then
  exit 0
fi

# ── mise installation ────────────────────────────────────────────────────────
# Pinned release with SHA256 verification — no curl|bash.
# To upgrade: update MISE_VERSION and MISE_SHA256 together.
MISE_VERSION="v2026.5.15"
MISE_SHA256="a86aa65c8ca48a548c3f9904853489383bb8cdebfd8f2cf8ddd18b675e03bbf4"
MISE_BIN="$HOME/.local/bin/mise"

if [ ! -x "$MISE_BIN" ]; then
  mkdir -p "$(dirname "$MISE_BIN")"
  MISE_TMP="$(mktemp)"
  trap 'rm -f "$MISE_TMP"' EXIT
  curl -fsSL \
    "https://github.com/jdx/mise/releases/download/${MISE_VERSION}/mise-${MISE_VERSION}-linux-x64" \
    -o "$MISE_TMP"
  echo "${MISE_SHA256}  ${MISE_TMP}" | sha256sum -c
  install -m 755 "$MISE_TMP" "$MISE_BIN"
fi

# ── tool installation ────────────────────────────────────────────────────────
# Move into project root so mise reads .mise.toml for the tool list.
PROJECT_ROOT="${CLAUDE_PROJECT_DIR:-$(git -C "$(dirname "$0")" rev-parse --show-toplevel 2>/dev/null || pwd)}"
cd "$PROJECT_ROOT"

"$MISE_BIN" trust "$PROJECT_ROOT/.mise.toml"
"$MISE_BIN" install

# Persist the mise-activated environment (PATH etc.) for the session.
if [ -n "${CLAUDE_ENV_FILE:-}" ]; then
  "$MISE_BIN" env -s bash >> "$CLAUDE_ENV_FILE"
fi

# ── npm dependencies ─────────────────────────────────────────────────────────
npm install

# npm 11 rewrites a cosmetic bin path in package-lock.json on every install
# (the `pi-ai` entry flips between "dist/cli.js" and "./dist/cli.js" depending
# on install state). That perpetual one-line diff makes the git-check stop hook
# nag every turn. Discard only that lockfile churn — this runs at session start,
# before any real work, so there is no intentional lockfile edit to lose.
git checkout -- package-lock.json 2>/dev/null || true
