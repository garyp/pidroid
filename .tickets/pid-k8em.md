---
id: pid-k8em
status: closed
deps: []
links: []
created: 2026-12-15T03:36:02Z
type: task
priority: 1
parent: pid-0bg8
tags: [ext-providers, owner, tests]
---
# Live check of the Tinfoil provider with a real key on a phone

Only the owner holds a Tinfoil key, and tests never use real keys, so the Tinfoil built-in has run only against a recorded attestation and a loopback mock. Its streamed, EHBP-encrypted replies have not run on the QuickJS phone runtime. On a phone with the PR's build: Settings > Providers > Tinfoil, enter the key; check the model list appears (fetched from /v1/models once a key is set); pick a model and chat; ask the agent to run tinfoil_status and check it reports verified with the release of tinfoilsh/confidential-model-router. Source: plan docs/superpowers/plans/2026-12-14-pidroid-v2-extension-providers.md Task 12 Step 3; Task 10 report.

## Acceptance Criteria

A Tinfoil chat completes on a phone, and tinfoil_status reports verified.


## Notes

**2026-12-16T11:21:06Z**

2026-12-16, owner: tested the PR 138 build on a phone with a real key. The model list appears, Tinfoil models chat, and the thinking levels work. The owner did not report a tinfoil_status check; closed at the owner's request.

**2026-12-16T11:21:36Z**

2026-12-16, owner: also ran tinfoil_status on the phone; it reported verified. Both acceptance criteria are met.
