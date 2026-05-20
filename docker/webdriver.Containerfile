# webdriver.Containerfile — Ubuntu-based image for running Tauri WebDriver
# integration tests locally (podman or docker), parity with the GitHub Actions
# webdriver.yml workflow which also targets ubuntu-latest.
#
# Build once (cached); re-run via scripts/test-webdriver-local.sh.
#
# Note: tauri-driver is NOT used. The test infrastructure uses the "connect to
# target" approach: the Tauri app is launched with WEBKIT_INSPECTOR_SERVER set,
# and WebKitWebDriver connects to it via --target. This avoids the
# "launch binary" path which requires the browser to handle --automation (which
# Tauri/Wry apps do not implement). See wdio.conf.ts for details.

FROM ubuntu:24.04

# Avoid interactive prompts during apt operations.
ENV DEBIAN_FRONTEND=noninteractive

# ── System packages ────────────────────────────────────────────────────────────
# Matches the packages installed by .github/workflows/webdriver.yml.
RUN apt-get update && apt-get install -y --no-install-recommends \
    # Tauri GTK/WebKit build deps
    libwebkit2gtk-4.1-dev \
    webkit2gtk-driver \
    libsoup-3.0-dev \
    librsvg2-dev \
    libgtk-3-dev \
    libayatana-appindicator3-dev \
    build-essential \
    pkg-config \
    libssl-dev \
    # Virtual display + readiness check utility
    xvfb \
    x11-utils \
    # D-Bus session bus (required for WebKit automation / remote inspector).
    # dbus-run-session provides a private per-process session bus without
    # requiring a full desktop session.
    dbus \
    # Toolchain bootstrapping
    curl \
    ca-certificates \
    git \
    # Useful for rustup non-interactive install
    unzip \
  && rm -rf /var/lib/apt/lists/*

# ── Node 24 (NodeSource) ───────────────────────────────────────────────────────
RUN curl -fsSL https://deb.nodesource.com/setup_24.x | bash - \
  && apt-get install -y --no-install-recommends nodejs \
  && rm -rf /var/lib/apt/lists/* \
  && node --version && npm --version

# ── Rust stable (rustup) ───────────────────────────────────────────────────────
# RUSTUP_HOME and the initial CARGO_HOME are baked into the image so the
# toolchain survives the volume mount at runtime.
#
# At runtime the pidroid-webdriver-cargo named volume is mounted at
# /cargo-cache-vol to provide a persistent cargo registry cache across runs
# (avoids re-downloading crates). The toolchain stays at /cargo and is never
# overwritten by the volume.
ENV CARGO_HOME=/cargo
ENV RUSTUP_HOME=/rustup
ENV PATH="/cargo/bin:/rustup/bin:${PATH}"

RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
    | sh -s -- -y --default-toolchain stable --profile minimal --no-modify-path \
  && rustc --version && cargo --version

# ── Environment for container runs ────────────────────────────────────────────
# At runtime, the cargo registry volume is mounted at /cargo-cache-vol.
# run-webdriver-in-container.sh sets CARGO_HOME=/cargo-cache-vol so that
# crates.io downloads accumulate there across runs. The toolchain binary at
# /cargo/bin/cargo respects the runtime CARGO_HOME env var.
ENV npm_config_cache=/npm-cache
# Virtual display created by the entrypoint script.
ENV DISPLAY=:99

# ── Entrypoint ─────────────────────────────────────────────────────────────────
# Starts Xvfb on :99, then wraps the command with dbus-run-session (private
# D-Bus session bus for WebKit automation), so signals propagate correctly and
# the container exits with the command's exit code.
COPY entrypoint.sh /usr/local/bin/entrypoint.sh
RUN chmod +x /usr/local/bin/entrypoint.sh

ENTRYPOINT ["/usr/local/bin/entrypoint.sh"]
CMD ["bash"]
