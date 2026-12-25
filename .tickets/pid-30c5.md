---
id: pid-30c5
status: open
deps: [pid-u6m1]
links: []
created: 2026-12-25T16:08:05Z
type: feature
priority: 3
parent: pid-u6m1
tags: [phase-3]
---
# Support local decision models on llama.cpp and LiteRT-LM

Local pi-ai classifier (decision) models on both engines, llama.cpp and LiteRT-LM. Owner request (2026-12-25): "it'd be nice to support decision models via both ML engines too." Owner decision (2026-12-25): a follow-up after local chat, not in the first version ("Follow up is fine").

Design: docs/superpowers/references/2026-12-25-local-models-research.md, section 7.4 (Decision models); licenses in section 8, on-device checks in section 9. In short: a local classifier API on the local provider and a "decide" engine request returning pi-ai ClassifierResult, with the same approvals and isolation rules as chat; a capability field in the model record (some GGUF decision models cannot chat). Order: LiteRT-LM decision engine (experimental C API) and llama.cpp label scoring by chat models; then native GGUF decision models (server-decision.cpp in the shim) and recommended entries. The first version makes room for this (request type, capability field, no assumption that a model can chat).

Open (report section 2, question Q): whether to add the MediaPipe Decision Maker library for LiteRT decision models that LiteRT-LM cannot run. It is a new dependency, so ask the owner when planning this; the recommendation is not now. Recheck upstream versions when work starts.

## Acceptance Criteria

models.classify() works with a local model on each of the llama.cpp and LiteRT-LM engines.

