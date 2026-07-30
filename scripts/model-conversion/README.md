# Model conversion: jinja-preserving `.litertlm`

Regenerates an on-device `.litertlm` for Qwen3-0.6B **with its Jinja chat
template preserved** (`use_jinja_template=True`). This is what makes the
on-device thinking control (`enable_thinking`) and structured `<tool_call>`
output actually work — the stock `litert-community/Qwen3-0.6B` artifact was
converted with the template stripped, so both were silently inert. Background:
[`docs/architecture/local-llm.md`](../../docs/architecture/local-llm.md).

## Regenerate the model

Only a container engine (podman or docker) is required on the host — no Python,
torch, or SDK install:

```bash
scripts/model-conversion/regenerate-model.sh
```

This builds the conversion image once, then runs it. The result is written to
`scripts/model-conversion/output/Qwen3-0.6B-jinja.litertlm` (+ `.sha256`).

- **CPU-only, no GPU.** Conversion is graph tracing + INT8 quantization, not
  training.
- **Cost:** ~1.5 GB base-model download + a CPU-only convert (~a few minutes for
  0.6B). Output is ~585 MiB.
- The entrypoint fails loudly if the embedded template lacks `enable_thinking`
  (i.e. if template preservation regressed) rather than emitting a broken
  artifact.

Override the base model or KV-cache length via env:

```bash
MODEL=Qwen/Qwen3-1.7B CACHE_LENGTH=2048 scripts/model-conversion/regenerate-model.sh
```

## Files

| File | Role |
|---|---|
| `Containerfile` | Builds the pinned toolchain image (Python 3.11, CPU torch 2.12.1, litert-torch 0.9.2). |
| `convert.sh` | Container entrypoint: `export_hf --use_jinja_template=True`, renames + sha256s the result, verifies template preservation. |
| `regenerate-model.sh` | Host runner: builds the image and runs the conversion into `./output/`. |

## Host it on Hugging Face (free)

Hosting one public ~585 MiB model is free on a free account — no card, no
bandwidth/download charges.

1. Sign up at <https://huggingface.co/join> (email or Google/GitHub SSO; verify
   email — a couple of minutes).
2. Create a public Model repo at <https://huggingface.co/new>.
3. Upload the artifact — either drag it into **Files and versions → Add File →
   Upload File** on the web, or via CLI:
   ```bash
   pip install -U huggingface_hub
   hf auth login   # paste a WRITE token from https://huggingface.co/settings/tokens
   hf upload <your-username>/Qwen3-0.6B-litertlm-jinja \
     scripts/model-conversion/output/Qwen3-0.6B-jinja.litertlm Qwen3-0.6B.litertlm
   ```
   (Large-file storage via Xet is automatic with a current client — nothing to
   configure.)
4. In the repo's `README.md` model card, set `license: apache-2.0` and note it
   is a conversion of [`Qwen/Qwen3-0.6B`](https://huggingface.co/Qwen/Qwen3-0.6B)
   (Apache-2.0; keep upstream attribution).

Then point the app/tests at it via `PIDROID_LOCAL_LLM_MODEL_REPO=<your-username>/<repo>`
(and `PIDROID_LOCAL_LLM_MODEL_FILENAME` if the file isn't the plain
`*.litertlm`).
