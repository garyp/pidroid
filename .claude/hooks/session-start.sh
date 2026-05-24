#!/bin/bash
set -euo pipefail

# Only run in Claude Code remote (web) environments.
if [ "${CLAUDE_CODE_REMOTE:-}" != "true" ]; then
  exit 0
fi

# Ensure Node 24 is active. The cloud image ships Node 20/21/22 but not 24;
# Node 24 is required for WebAssembly.Suspending + WebAssembly.promising (JSPI).
NVM_DIR="${NVM_DIR:-$HOME/.nvm}"

# Install nvm if not present.
if [ ! -s "$NVM_DIR/nvm.sh" ]; then
  curl -o- https://raw.githubusercontent.com/nvm-sh/nvm/v0.40.3/install.sh | bash
fi

# Load nvm (ignore the exit-code-3 from the source; it's a version-check side effect).
set +e
# shellcheck source=/dev/null
source "$NVM_DIR/nvm.sh"
set -e

# Move into the project root so nvm reads .nvmrc for the version.
cd "${CLAUDE_PROJECT_DIR:-$(git -C "$(dirname "$0")" rev-parse --show-toplevel 2>/dev/null || pwd)}"

# Install and activate the Node version declared in .nvmrc.
nvm install
nvm use

# Persist the selected Node bin on PATH for the rest of this Claude Code session.
NODE_BIN="$(nvm which current | xargs dirname)"
if [ -n "${CLAUDE_ENV_FILE:-}" ]; then
  echo "export PATH=\"$NODE_BIN:\$PATH\"" >> "$CLAUDE_ENV_FILE"
fi

# Install npm dependencies (takes advantage of container-state caching).
npm install
