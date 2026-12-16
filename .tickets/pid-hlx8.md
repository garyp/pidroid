---
id: pid-hlx8
status: open
deps: []
links: []
created: 2026-12-16T10:40:10Z
type: task
priority: 3
parent: pid-0bg8
tags: [ext-providers, tinfoil, spike]
---
# Spike: Tinfoil audio models (transcription, speech, realtime)

Can the agent use Tinfoil's audio models: whisper-large-v3-turbo (/v1/audio/transcriptions), voxtral-small-24b (/v1/audio/transcriptions, /v1/audio/translations), qwen3-tts and voxtral-tts (/v1/audio/speech), voxtral-mini-4b-realtime (/v1/realtime)? Owner request 2026-12-16. Tinfoil lists it in /v1/models (recorded in runtime-js/test/fixtures/tinfoil/models.json); the Tinfoil provider (runtime-js/src/builtins/tinfoil/provider.ts) lists only chat models today. Requests must go through the enclave client (enclave.ts) so the body is sealed to the attested enclave, and egress allows only Tinfoil's inference origin. Check pi-ai and Pi Durable for an existing type or pattern first, and say in the findings what upstream offers. Questions: what pi-ai offers for audio; sealed audio upload and response through the enclave client; where audio comes from and goes to in the app (attachments, playback); realtime over a sealed stream.

## Acceptance Criteria

A written feasibility finding per capability and follow-up tickets, or a reason not to.

