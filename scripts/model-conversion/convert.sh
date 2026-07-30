#!/usr/bin/env bash
# Container entrypoint: convert ${MODEL} to a jinja-preserving .litertlm in /out.
# Runs inside the image built from this directory's Containerfile.
set -euo pipefail

MODEL="${MODEL:-Qwen/Qwen3-0.6B}"
OUTDIR="${OUTDIR:-/out}"
CACHE_LENGTH="${CACHE_LENGTH:-2048}"
# USE_FP16=True would make the KV cache fp16 instead of fp32 (halving cache
# memory) via export_hf's undocumented experimental_use_fp16 kwarg. It is OFF by
# default because it currently FAILS to convert Qwen3-0.6B with this toolchain
# (litert-torch 0.9.2): the mixed-precision export raises
# `RuntimeError: expected scalar type torch.float32 but found torch.float16`
# (the #984-class experimental-fp16 breakage). LiteRT-LM offers no int8 KV cache
# and no runtime cache-dtype knob, so on a dense-attention model like Qwen3 the
# only working lever for cache memory is CACHE_LENGTH. Leave this False unless a
# newer toolchain fixes the fp16 path (and never combine it with split-cache,
# which hardcodes fp32 anyway).
USE_FP16="${USE_FP16:-False}"
# EXTERNALIZE_EMBEDDER=True exports the token embedding table as its own tflite
# section inside the SAME .litertlm bundle (still one file) so LiteRT-LM can
# memory-map it. OFF by default: measured on Qwen3-0.6B (emulator), it gave NO
# resident-RAM reduction (~980 MB after load either way) while GROWING the file
# ~158 MB (585→735 MB) because the separated embedder is stored less
# compressed. The theoretical win — those pages becoming file-backed/reclaimable
# under memory pressure — is real but unobservable with slack RAM and is offset
# by the bigger download; not worth it for this model. Google leans on it for
# Gemma's much larger (~1.1 GB) embedding, a different regime. Left available
# for models where the embedding dominates the footprint.
EXTERNALIZE_EMBEDDER="${EXTERNALIZE_EMBEDDER:-False}"
slug="$(basename "$MODEL")"
work="$(mktemp -d)"

echo ">> Converting ${MODEL} (use_jinja_template=True, cache_length=${CACHE_LENGTH}, fp16_cache=${USE_FP16}, externalize_embedder=${EXTERNALIZE_EMBEDDER})"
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
  --cache_length="$CACHE_LENGTH" \
  --experimental_use_fp16="$USE_FP16" \
  --externalize_embedder="$EXTERNALIZE_EMBEDDER"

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
