#!/usr/bin/env bash
# Container entrypoint: convert ${MODEL} to a jinja-preserving .litertlm in /out.
# Runs inside the image built from this directory's Containerfile.
set -euo pipefail

MODEL="${MODEL:-Qwen/Qwen3-0.6B}"
OUTDIR="${OUTDIR:-/out}"
CACHE_LENGTH="${CACHE_LENGTH:-1024}"
slug="$(basename "$MODEL")"
work="$(mktemp -d)"

echo ">> Converting ${MODEL} (use_jinja_template=True, cache_length=${CACHE_LENGTH})"
echo ">> This downloads the base model (~1.5 GB) and runs a CPU-only conversion (~a few minutes)."

# export_hf: download → re-author → quantize (default dynamic INT8) → package.
# --use_jinja_template=True embeds the model's real chat template into
# llm_metadata.jinja_prompt_template, which is what makes enable_thinking bind
# and tool-call rendering work. --externalize_embedder is the documented
# workaround if a plain run ever errors on Qwen3's GATHER/FLOOR_DIV lowering;
# not needed for Qwen3-0.6B as of the pinned toolchain.
python -m litert_torch.generative.export_hf \
  --model="$MODEL" \
  --output_dir="$work" \
  --use_jinja_template=True \
  --cache_length="$CACHE_LENGTH"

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
