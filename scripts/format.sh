#!/usr/bin/env bash
# Formats everything the format checks check, or with --check only checks it. scripts/test.sh and
# scripts/pr-checks.sh call it for their checks, so the two cover the same files.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

usage() {
  echo "usage: scripts/format.sh [--check] [rust|dart]...   (default: format both)"
}

check=0 rust=0 dart=0
args=("$@")
for arg in "$@"; do
  case "$arg" in
    --check) check=1 ;;
    rust) rust=1 ;;
    dart) dart=1 ;;
    -h | --help) usage; exit 0 ;;
    *) echo "FAIL: unknown argument $arg" >&2; usage >&2; exit 2 ;;
  esac
done
if [ "$rust$dart" = 00 ]; then rust=1 dart=1; fi

# Tools that are not on PATH come from mise.
if { [ "$rust" = 1 ] && ! command -v rustfmt >/dev/null; } || { [ "$dart" = 1 ] && ! command -v dart >/dev/null; }; then
  export PATH="$PATH:$HOME/.local/bin"
  if [ -z "${PIDROID_FORMAT_IN_MISE:-}" ] && command -v mise >/dev/null; then
    export MISE_AUTO_INSTALL=0 MISE_EXEC_AUTO_INSTALL=0 PIDROID_FORMAT_IN_MISE=1
    cd "$ROOT"
    exec mise exec -- "$ROOT/scripts/format.sh" ${args[@]+"${args[@]}"}
  fi
fi

# `cargo fmt` finds modules by their `mod` items, and those inside a macro call are not items to
# it: the `frb_hidden!` modules of pidroid-core (lib.rs, ui/mod.rs) are named here, each file
# directly (rustfmt follows their own `mod` items). The generated builtin_table.rs is
# `#[rustfmt::skip]`: its generator keeps its layout.
frb_hidden_files() {
  local dir="$1" root="$1/lib.rs" mod
  [ -f "$root" ] || root="$dir/mod.rs"
  for mod in $(awk '/^frb_hidden! \{/ { inside = 1; next } inside && /^\}/ { inside = 0 } inside' "$root" |
    grep -oE 'mod [a-z_0-9]+;' | awk '{ print $2 }' | tr -d ';'); do
    if [ -f "$dir/$mod.rs" ]; then echo "$dir/$mod.rs"; elif [ -f "$dir/$mod/mod.rs" ]; then echo "$dir/$mod/mod.rs"; else
      echo "FAIL: no file for frb_hidden module $mod in $dir" >&2
      return 1
    fi
  done
}

format_rust() {
  local core_src="$ROOT/core/pidroid-core/src" hidden hidden_ui edition flags=()
  if [ "$check" = 1 ]; then flags=(--check); fi
  hidden="$(frb_hidden_files "$core_src")" && hidden_ui="$(frb_hidden_files "$core_src/ui")" || exit 1
  if [ "$(wc -l <<<"$hidden")" -lt 30 ] || [ "$(wc -l <<<"$hidden_ui")" -lt 5 ]; then
    echo "FAIL: found only $(wc -l <<<"$hidden") + $(wc -l <<<"$hidden_ui") frb_hidden module files: rustfmt would read too little" >&2
    exit 1
  fi
  edition="$(sed -n 's/^edition = "\([0-9]*\)"/\1/p' "$ROOT/core/Cargo.toml")"
  cd "$ROOT/core"
  cargo fmt --all ${flags[@]+"${flags[@]}"}
  # shellcheck disable=SC2086
  rustfmt ${flags[@]+"${flags[@]}"} --edition "$edition" $hidden $hidden_ui
}

format_dart() {
  local flags=()
  if [ "$check" = 1 ]; then flags=(--output=none --set-exit-if-changed); fi
  cd "$ROOT/ui"
  # The package configuration sets the language version, and with it the style.
  [ -f .dart_tool/package_config.json ] || flutter pub get
  # Every Dart file outside the generated output (frb's lib/src/rust, Pigeon's host_api.g.dart).
  find lib test integration_test pigeons -name '*.dart' -not -path 'lib/src/rust/*' -not -name '*.g.dart' -print0 |
    xargs -0 dart format ${flags[@]+"${flags[@]}"}
}

if [ "$rust" = 1 ]; then (format_rust); fi
if [ "$dart" = 1 ]; then (format_dart); fi
