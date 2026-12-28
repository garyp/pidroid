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

**2026-12-28T16:56:52Z**

Owner (2026-12-28): the end goal is settled. The two-part Rust split is a milestone; the second half then moves into JavaScript ("We're not going to stop at just having 2 separate halves in Rust"). Recorded as owner decision 38. The design is docs/superpowers/specs/2026-12-28-trusted-side-design.md, passed by an independent review; it replaces the proposal of 2026-12-27. Steps and the releases they aim at (product manager's call with the architect, not the owner's decision): step 0 in 2.5.0 and 2.6.0 (pid-50fs, pid-qabj, pid-fixt, the phone trial pid-kmjn, and new core code placed on the side it will live on); the split in Rust in 2.7.0; the trusted JavaScript process in 2.8.0; permission decisions move in 2.9.0 with the adversarial review rerun; changing that code from the phone in 2.10.0. Open with the owner: the three questions in the design's section 11.

**2026-12-28T19:15:26Z**

Owner (2026-12-28), answers to the three questions in section 11 of docs/superpowers/specs/2026-12-28-trusted-side-design.md. Question 1, settled, in his words: "a key on the phone is fine." Question 3, settled, in his words: "if there's an app update and I've changed something locally, can we handle it using the same process we're currently using for app updates to the agent JavaScript process, where it rebases the commits on top of the new version, and if there's problems, it blocks them and puts an inbox notice and all of that kind of stuff. So can we just follow the exact same process here? I don't think anything changes, does it?" How the architect applies it (not the owner's words): no fingerprint is asked after an update when the local change carries over cleanly; a change that is set aside comes back through a normal review with a fingerprint; after a restore on another phone, local changes to the security rules are offered for review again. The product manager has no objection to these. Question 2 (network access for the trusted JavaScript) is still open: the owner asked which process was meant and whether the trusted JavaScript should have network access, allowed by default, and has been asked to confirm. Nothing is recorded for it yet, and the design is not committed again until its reviewer has passed the changed part.
