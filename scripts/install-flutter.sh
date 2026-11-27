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
  tar -xJf "$DIR/$ARCHIVE" -C "$DIR/extract"
  mv "$DIR/extract/flutter" "$FLUTTER_ROOT"
  rmdir "$DIR/extract"
  rm -f "$DIR/$ARCHIVE"
fi

export FLUTTER_ROOT PATH="$FLUTTER_ROOT/bin:$PATH"
# The archive is a git checkout owned by whoever extracted it; tell git it is safe either way.
git config --global --get-all safe.directory | grep -qxF "$FLUTTER_ROOT" ||
  git config --global --add safe.directory "$FLUTTER_ROOT"

flutter config --no-analytics --android-sdk "$ANDROID_HOME" >/dev/null
dart --disable-analytics >/dev/null 2>&1 || true
if ! flutter --version | tee /dev/stderr | grep -q "^Flutter $VERSION "; then
  echo "FAIL: flutter --version does not report $VERSION" >&2
  exit 1
fi
flutter precache --android

if ! flutter_rust_bridge_codegen --version 2>/dev/null | grep -qF "$FRB_VERSION"; then
  cargo install flutter_rust_bridge_codegen --version "$FRB_VERSION" --locked
fi
flutter_rust_bridge_codegen --version
# The codegen reads the crate through cargo-expand and would install the newest one, unpinned.
if ! cargo expand --version 2>/dev/null | grep -qF "$CARGO_EXPAND_VERSION"; then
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
