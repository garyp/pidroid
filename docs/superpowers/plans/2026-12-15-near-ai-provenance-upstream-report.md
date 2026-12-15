# Draft upstream report: NEAR AI SDK provenance checks reject the live deployment

For the owner to file at https://github.com/nearai/inference-sdk/issues (this session can't post there). Context:
ticket `pid-62to`; the NEAR AI built-in is parked on branch `claude/near-ai-provider-parked` until this is resolved.

---

**Title:** `verifyComposeManagerDeploymentImageProvenance` and `verifyDeploymentImageProvenance` reject the current
cloud-api deployment

**Version:** `@nearai/inference-sdk` 0.4.0 (latest as of 2026-12-15).

**What we did:** fetched the model attestation report for `Qwen/Qwen3.6-35B-A3B-FP8` from
`https://cloud-api.near.ai/v1/attestation/report` (2026-12-15T03:07Z) and ran both provenance checks on its
deployment, with policies pinning `nearaidev/vllm-proxy-rs` to `nearai/inference-proxy` and
`nearaidev/compose-manager` to `nearai/compose-manager` (workflow `.github/workflows/build.yml`).

**What happens:**

1. `verifyComposeManagerDeploymentImageProvenance` fails with `provenance.deployment_images_invalid`
   (`invalid_docker_compose`). The cause is the YAML parser's "Excessive alias count indicates a resource exhaustion
   attack". The latest `compose_up` names `nearai/cvm-compose-files` `prod/pack-small-models.yaml` at
   `7b1b611c99a5ca1353cc9e07c93445d4b9eb64a5` (SHA-256 `a08263aa…7111`, which matches), and that file uses more aliases
   than the parser's default limit.
2. Past the parser, the latest `compose_up` lists only the services `dcgm-shared-gpu3`, `model-sg-flux2-klein-4b-tp1` and
   `model-vllm-whisper-large-v3-tp1`. None of them uses `nearaidev/vllm-proxy-rs`, so the check would fail with
   `image_missing`. The service that serves the attested model (`proxy-qwen36-35b-a3b`) appears in no `compose_up`
   action of the report, so a client can't find which deploy started it.
3. `verifyDeploymentImageProvenance` on the measured `app_compose` fails with `unresolved_image` for
   `otelcol-management`: its images are written `${OTELCOL_MANAGEMENT_IMAGE:-nearaidev/…@sha256:…}`, and the SDK refuses
   any image containing `$`.

**What we'd like:** a documented way for a client to verify the build provenance of the image serving a given model on
the current deployment: either the compose-manager evidence names the action that started that model's services, or the
SDK selects services by model, parses the compose files NEAR actually ships, and resolves `${VAR:-default}` images when
the variable is not set in the measured environment.
