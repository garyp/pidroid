---
id: pid-sov5
status: open
deps: [pid-8far]
links: []
created: 2026-12-07T00:00:00Z
type: epic
priority: 2
tags: [phase-10, security]
---
# Phase 10: The signed trusted side

The trusted/untrusted two-actor split (owner, 2026-12-04; open design).

- Goal: change the app from the phone without a Rust build or a new APK. Priorities: agent behavior and tools, then screens, then security rules.
- Shape: an **untrusted actor** (Durable harness, extensions and model output in one JS environment; codemode stays its own child process); a **trusted actor** (a separate JS process taking over the policy logic now in Rust: broker, grants, approvals, skill and extension review, surfaces); and a **thin Rust kernel** (secrets, the secret-injecting egress proxy, VFS mounts, process isolation, signature checks), so a bad trusted-JS update still cannot leak a secret or reach an unapproved host.
- It fits Pi Durable: the untrusted side keeps reaching the trusted side through the seams it uses today (storage, `ExecutionEnv`, egress, approvals); only the implementer changes from Rust to trusted JS.
- Fingerprint-signed trusted JS and an independent review. This changes the security boundary, so it re-runs the old Phase 4 adversarial review.
- Open: the actor-to-actor API; how a trusted-actor update is signed and approved (owner key, diff on a trusted screen, never installable by the agent); whether Chord's workers/links run on QuickJS; Flutter screens still need an APK (A2UI surfaces and extension UI slots are the runtime path).
- Per-extension isolation is dropped (owner, 2026-12-12): all untrusted JS shares one runtime (owner decision 13, docs/superpowers/decisions/2026-11-24-pidroid-v2-owner-decisions.md), and per-extension permissions stay advisory (decision 14).
- Numbering history: this was the second half of old Phase 11, then 9 (2026-12-12), now 10. Own brainstorm.

## Notes

**2026-12-27T01:50:30Z**

Owner (2026-12-27): moved up. The design (pid-32cv) is in the release after 2.3.0 (epic pid-tg2e), alongside pid-8far. The build is not scheduled yet.
