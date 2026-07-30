#!/usr/bin/env bash
# Container entrypoint: convert ${MODEL} to a jinja-preserving .litertlm in /out.
# Runs inside the image built from this directory's Containerfile.
set -euo pipefail

MODEL="${MODEL:-Qwen/Qwen3-0.6B}"
OUTDIR="${OUTDIR:-/out}"
CACHE_LENGTH="${CACHE_LENGTH:-2048}"
slug="$(basename "$MODEL")"
work="$(mktemp -d)"

# Optional export_hf knobs. LEFT UNSET by default: when the env var is not set we
# do NOT pass the flag at all, so export_hf's own default applies. Set the env
# var only to deviate from that default.
#
#   USE_FP16=True             fp16 KV cache (would halve cache memory). BROKEN
#     for Qwen3-0.6B on litert-torch 0.9.2 — the mixed-precision export raises
#     "expected scalar type torch.float32 but found torch.float16" (#984-class).
#     LiteRT-LM has no int8 KV cache and no runtime cache-dtype knob, so on a
#     dense model CACHE_LENGTH is the only working cache-memory lever. Don't
#     combine with split-cache (hardcodes fp32).
#   EXTERNALIZE_EMBEDDER=True mmap the embedding table as its own bundle section.
#     Measured on Qwen3-0.6B (emulator): NO resident-RAM win (~980 MB either way)
#     and GROWS the file ~158 MB (585→735 MB, embedder stored less compressed).
#     Only helps under memory pressure / for embedding-dominated models (Gemma).
extra_args=()
[ -n "${USE_FP16:-}" ] && extra_args+=(--experimental_use_fp16="$USE_FP16")
[ -n "${EXTERNALIZE_EMBEDDER:-}" ] && extra_args+=(--externalize_embedder="$EXTERNALIZE_EMBEDDER")

echo ">> Converting ${MODEL} (use_jinja_template=True, cache_length=${CACHE_LENGTH}) ${extra_args[*]:-}"
echo ">> This downloads the base model (~1.5 GB) and runs a CPU-only conversion (~a few minutes)."

# export_hf: download → re-author → quantize (default dynamic INT8) → package.
# --use_jinja_template=True embeds the model's real chat template into
# llm_metadata.jinja_prompt_template — the thing that makes enable_thinking bind
# and tool-call rendering work. cache_length sets the KV-cache size (2048 tokens
# ≈ 448 MiB fp32 for Qwen3-0.6B; kept in sync with the catalog's contextWindow).
# Everything else is left at export_hf's defaults unless a knob above is set.
python -m litert_torch.generative.export_hf \
  --model="$MODEL" \
  --output_dir="$work" \
  --use_jinja_template=True \
  --cache_length="$CACHE_LENGTH" \
  "${extra_args[@]}"

out="${OUTDIR}/${slug}-jinja.litertlm"
mkdir -p "$OUTDIR"
mv "${work}/model.litertlm" "$out"

# Self-check: the entire point is template preservation. A stripped-template
# conversion silently produces a file with no `enable_thinking` hook, which is
# exactly the broken artifact we're replacing — fail loudly rather than ship it.
if grep -aq 'enable_thinking' "$out"; then
  echo ">> OK: embedded template contains enable_thinking (thinking control + tool rendering will bind)"
else
  echo ">> ERROR: 'enable_thinking' NOT found in ${out} — the conversion did not preserve the Jinja" >&2
  echo ">>        template. Do NOT use this artifact; investigate use_jinja_template handling." >&2
  exit 1
fi

sha256sum "$out" | tee "${out}.sha256"
echo ">> Done: ${out} ($(du -h "$out" | cut -f1))"
