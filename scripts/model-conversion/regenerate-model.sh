#!/usr/bin/env bash
# Regenerate the jinja-preserving Qwen3-0.6B `.litertlm` from scratch.
#
# The ONLY host requirement is a container engine (podman or docker). Everything
# else — Python, torch, litert-torch, the base-model download — happens inside
# the image. Output lands in ./output/.
#
# Usage:
#   scripts/model-conversion/regenerate-model.sh
#   MODEL=Qwen/Qwen3-1.7B scripts/model-conversion/regenerate-model.sh   # other base model
#   CONTAINER_ENGINE=docker scripts/model-conversion/regenerate-model.sh # force docker
set -euo pipefail
cd "$(dirname "$0")"

engine="${CONTAINER_ENGINE:-}"
if [ -z "$engine" ]; then
  if command -v podman >/dev/null 2>&1; then engine=podman
  elif command -v docker >/dev/null 2>&1; then engine=docker
  else
    echo "error: need podman or docker on PATH (set CONTAINER_ENGINE to override)." >&2
    exit 1
  fi
fi

img="litertlm-jinja-convert"
echo ">> [1/2] Building conversion image with ${engine} (one-time; installs the toolchain)…"
"$engine" build -t "$img" -f Containerfile .

mkdir -p output
echo ">> [2/2] Running conversion (downloads the base model + converts, CPU-only)…"
# Pass MODEL / CACHE_LENGTH / USE_FP16 through ONLY when the caller set them, so
# convert.sh stays the single source of the defaults (a hardcoded default here
# would silently override it — that bug shipped a cache_length=1024 build once).
# :Z relabels the bind mount for SELinux hosts (no-op elsewhere).
env_args=()
[ -n "${MODEL:-}" ] && env_args+=(-e "MODEL=$MODEL")
[ -n "${CACHE_LENGTH:-}" ] && env_args+=(-e "CACHE_LENGTH=$CACHE_LENGTH")
[ -n "${USE_FP16:-}" ] && env_args+=(-e "USE_FP16=$USE_FP16")
[ -n "${EXTERNALIZE_EMBEDDER:-}" ] && env_args+=(-e "EXTERNALIZE_EMBEDDER=$EXTERNALIZE_EMBEDDER")
"$engine" run --rm \
  "${env_args[@]}" \
  -v "$PWD/output:/out:Z" \
  "$img"

echo ">> Artifact(s) in $(pwd)/output:"
ls -la output/
