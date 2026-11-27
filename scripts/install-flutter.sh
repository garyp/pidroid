#!/usr/bin/env bash
# Installs the pinned Flutter SDK (SHA-256 checked) and flutter_rust_bridge_codegen, and points
# ui/android/local.properties at them. Idempotent: a verified install is reused.
#
#   scripts/install-flutter.sh
#
# Needs ANDROID_HOME. Installs into ${PIDROID_FLUTTER_DIR:-$HOME/.cache/pidroid-flutter}/3.50.1/.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

VERSION="3.50.1"
ARCHIVE="flutter_linux_${VERSION}-stable.tar.xz"
URL="https://storage.googleapis.com/flutter_infra_release/releases/stable/linux/$ARCHIVE"
SHA256="4ad17fc8462fbcef2ba19ff4a78c0a16b7147fde1add8578e267ea62cdb92678"
FRB_VERSION="2.13.0"
CARGO_EXPAND_VERSION="1.0.127"

: "${ANDROID_HOME:?set ANDROID_HOME (see ui/android/README.md)}"
DIR="${PIDROID_FLUTTER_DIR:-$HOME/.cache/pidroid-flutter}/$VERSION"
FLUTTER_ROOT="$DIR/flutter"
mkdir -p "$DIR"

if [ ! -x "$FLUTTER_ROOT/bin/flutter" ]; then
  if [ ! -f "$DIR/$ARCHIVE" ] || ! echo "$SHA256  $DIR/$ARCHIVE" | sha256sum -c --quiet - 2>/dev/null; then
    echo "== downloading $ARCHIVE =="
    curl -fL --retry 3 -o "$DIR/$ARCHIVE.part" "$URL"
    mv "$DIR/$ARCHIVE.part" "$DIR/$ARCHIVE"
  fi
  echo "$SHA256  $DIR/$ARCHIVE" | sha256sum -c - || {
    echo "FAIL: $ARCHIVE does not match the pinned SHA-256; deleted" >&2
    rm -f "$DIR/$ARCHIVE"
    exit 1
  }
  echo "== extracting =="
  rm -rf "$DIR/extract"
  mkdir "$DIR/extract"
  # --no-same-owner: as root, tar would keep the archive's owner (uid 1000), and git then
  # refuses the checkout as "dubious ownership".
  tar --no-same-owner -xJf "$DIR/$ARCHIVE" -C "$DIR/extract"
  mv "$DIR/extract/flutter" "$FLUTTER_ROOT"
  rmdir "$DIR/extract"
  rm -f "$DIR/$ARCHIVE"
fi

# An install extracted before --no-same-owner (as root) is owned by the archive's uid: give it
# to this user rather than adding a safe.directory to the user's git config. Only root can
# have extracted it so, and only root can chown it back.
if [ "$(stat -c %u "$FLUTTER_ROOT")" != "$(id -u)" ]; then
  echo "== $FLUTTER_ROOT is owned by uid $(stat -c %u "$FLUTTER_ROOT"); taking ownership =="
  chown -R "$(id -u):$(id -g)" "$FLUTTER_ROOT"
fi

export FLUTTER_ROOT PATH="$FLUTTER_ROOT/bin:$PATH"

flutter config --no-analytics --android-sdk "$ANDROID_HOME" >/dev/null
dart --disable-analytics >/dev/null 2>&1 || true
# Captured first: `grep -q` exits at its match, and the writer's SIGPIPE fails the pipeline.
version_out="$(flutter --version)"
echo "$version_out"
if ! grep "^Flutter $VERSION " <<<"$version_out" >/dev/null; then
  echo "FAIL: flutter --version does not report $VERSION" >&2
  exit 1
fi
flutter precache --android

if ! grep -F "$FRB_VERSION" <<<"$(flutter_rust_bridge_codegen --version 2>/dev/null)" >/dev/null; then
  cargo install flutter_rust_bridge_codegen --version "$FRB_VERSION" --locked
fi
flutter_rust_bridge_codegen --version
# The codegen reads the crate through cargo-expand and would install the newest one, unpinned.
if ! grep -F "$CARGO_EXPAND_VERSION" <<<"$(cargo expand --version 2>/dev/null)" >/dev/null; then
  cargo install cargo-expand --version "$CARGO_EXPAND_VERSION" --locked
fi

cat >"$ROOT/ui/android/local.properties" <<EOF
flutter.sdk=$FLUTTER_ROOT
sdk.dir=$ANDROID_HOME
EOF

echo
echo "Flutter $VERSION installed. Add to your shell:"
echo "  export FLUTTER_ROOT=\"$FLUTTER_ROOT\""
echo "  export PATH=\"\$FLUTTER_ROOT/bin:\$PATH\""
