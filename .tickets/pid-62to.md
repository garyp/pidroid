---
id: pid-62to
status: open
deps: [pid-kqe1]
links: []
created: 2026-12-15T03:37:35Z
type: task
priority: 2
parent: pid-0bg8
tags: [ext-providers, security]
---
# NEAR AI built-in: code provenance check, review and follow-up PR

NEAR AI was made a nice-to-have (owner, 2026-12-15) and moves to a follow-up PR from branch claude/near-ai-provider-1797305841 (commits c77d0a2, ad5250f), reverted from the extension-providers PR. Done: the built-in, E2EE v4, reply signatures, strict build redirects, TCB UpToDate only and a 1 h key lifetime (owner rulings). Missing (owner ruling, required): check the enclave's code provenance with the SDK's verifyComposeManagerDeploymentImageProvenance, pinning nearaidev/vllm-proxy-rs to nearai/inference-proxy and nearaidev/compose-manager to nearai/compose-manager (workflow .github/workflows/build.yml), declaring https://api.github.com and https://tuf-repo-cdn.sigstore.dev as keyless origins and routing the Sigstore TUF fetch through providerFetch with another patches entry. Blocked in the cloud session: api.github.com answers 403 'GitHub access to this repository is not enabled for this session' for the nearai repos, so fixtures can't be recorded there; the owner needs to allow access (or record fixtures elsewhere). Then a scoped re-review of the fix round, and the PR. Report: .superpowers/sdd/2026-12-14-pidroid-v2-extension-providers/task-11-report.md (local).


## Notes

**2026-12-15T03:38:18Z**

2026-12-15: add_repo(nearai/inference-proxy, read) answered read_available: anonymous git clone/fetch only. The GitHub REST API (attestations, which the provenance check calls on api.github.com) stays out of reach for unattached repos, so fixtures still can't be recorded here. Options: record them on another machine, or ask the owner how to give the session api.github.com reads for the nearai repos.

**2026-12-15T15:48:58Z**

2026-12-15: parked (owner) until the NEAR SDK can verify the live deployment. The NEAR commits are rebased onto main on branch claude/near-ai-provider-parked (tests pass). @nearai/inference-sdk 0.4.0 (latest) rejects NEAR's live deployment on both provenance routes, before any GitHub request: (1) verifyComposeManagerDeploymentImageProvenance: the compose file prod/pack-small-models.yaml exceeds the YAML parser's alias limit (invalid_docker_compose), and the latest compose_up's services don't include nearaidev/vllm-proxy-rs (image_missing); (2) verifyDeploymentImageProvenance on the measured app_compose: unresolved_image for ${VAR:-default} images. Draft upstream report: docs/superpowers/plans/2026-12-15-near-ai-provenance-upstream-report.md. The compose file is public through git (no API needed); only the attestation fetches need api.github.com, and the owner will run a recording script for them once upstream works. Sigstore TUF (tuf-repo-cdn.sigstore.dev) is reachable from cloud sessions; @freedomofpress/tuf-browser dist/tuf.js needs a patches entry for its fetch.
