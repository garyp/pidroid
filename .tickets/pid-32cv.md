---
id: pid-32cv
status: closed
deps: [pid-2jly]
links: []
created: 2026-12-27T01:50:30Z
type: task
priority: 1
parent: pid-sov5
tags: [phase-10, design, security, release-2-5]
---
# Design the signed trusted side: brainstorm and spec

The design work for pid-sov5, scheduled for the release after 2.3.0 (owner, 2026-12-27; epic pid-tg2e). The build is not scheduled.

Do the brainstorm with the owner, then write the spec, with the architect involved throughout. Settle the open questions the epic lists: the interface between the untrusted and trusted processes; how a trusted update is signed and approved (owner key, diff on a trusted screen, never installable by the assistant); whether Chord's workers and links run on QuickJS; what stays in the Rust kernel. Check the design against owner decisions 13, 34, 35 and 36. Consider with it pid-jlvo (extensions as registered objects) and pid-a2ta (sorting built-ins into extensions and core), which touch the same boundary. Say how the adversarial security review will be rerun, and split the build into tickets under pid-sov5.

## Acceptance Criteria

A spec in docs/superpowers/specs, reviewed by the architect and approved by the owner, with the build split into tickets under pid-sov5.


## Notes

**2026-12-27T02:27:06Z**

2026-12-27: pid-1at8 (request inspectors) is part of this design. Owner question to settle here: keep the Rust push guard until the trusted side exists (architect and product manager both recommend keeping it), or remove it once pid-nwc3 lands and accept the 2.2.0 limit again.

**2026-12-27T02:38:15Z**

Owner (2026-12-27): moved to 2.5.0 (epic pid-brni), since it starts with a brainstorm with the owner. The push-guard question is settled: the owner had it removed from Rust (pid-2qwm), accepting enforcement only for code going through the extension.

**2026-12-27T19:45:38Z**

Architect's survey (pid-a2ta, section 4): decide here what happens to Anytype, the one named third-party product left in the Rust core, and cite the survey's Rust table.

**2026-12-27T19:49:38Z**

2026-12-27: the architect's proposal is docs/superpowers/specs/2026-12-27-trusted-side-proposal.md (a draft to start the owner's brainstorm from). It recommends first making the Rust core a thin kernel in shape, still all Rust, and deciding again before any trusted JavaScript, because the trusted side buys only the third of the owner's priorities and changes owner decision 13. Settled between product and architect, pending the owner: the list of reachable hosts stays under kernel-drawn confirmation; the key question (device key or release key) and Anytype are decided only if and when the work goes past the kernel split. For the owner: stop at the thin kernel for now, or go on to trusted JavaScript.

**2026-12-28T16:56:53Z**

Owner (2026-12-28): the end goal is settled. The two-part Rust split is a milestone; the second half then moves into JavaScript ("We're not going to stop at just having 2 separate halves in Rust"). Recorded as owner decision 38. The design is docs/superpowers/specs/2026-12-28-trusted-side-design.md, passed by an independent review; it replaces the proposal of 2026-12-27. Steps and the releases they aim at (product manager's call with the architect, not the owner's decision): step 0 in 2.5.0 and 2.6.0 (pid-50fs, pid-qabj, pid-fixt, the phone trial pid-kmjn, and new core code placed on the side it will live on); the split in Rust in 2.7.0; the trusted JavaScript process in 2.8.0; permission decisions move in 2.9.0 with the adversarial review rerun; changing that code from the phone in 2.10.0. Open with the owner: the three questions in the design's section 11.

**2026-12-28T19:15:26Z**

Owner (2026-12-28), answers to the three questions in section 11 of docs/superpowers/specs/2026-12-28-trusted-side-design.md. Question 1, settled, in his words: "a key on the phone is fine." Question 3, settled, in his words: "if there's an app update and I've changed something locally, can we handle it using the same process we're currently using for app updates to the agent JavaScript process, where it rebases the commits on top of the new version, and if there's problems, it blocks them and puts an inbox notice and all of that kind of stuff. So can we just follow the exact same process here? I don't think anything changes, does it?" How the architect applies it (not the owner's words): no fingerprint is asked after an update when the local change carries over cleanly; a change that is set aside comes back through a normal review with a fingerprint; after a restore on another phone, local changes to the security rules are offered for review again. The product manager has no objection to these. Question 2 (network access for the trusted JavaScript) is still open: the owner asked which process was meant and whether the trusted JavaScript should have network access, allowed by default, and has been asked to confirm. Nothing is recorded for it yet, and the design is not committed again until its reviewer has passed the changed part.

**2026-12-28T19:19:26Z**

Owner (2026-12-28), on question 2 of section 11 (network access for the trusted JavaScript), two messages in his words. First: "In general, I'm not even sure the trusted JavaScript needs to be locked down to no network access. Seeing as how it's trusted, maybe it's okay to give it network access. Do you foresee a situation where that would be a security problem? The network access should still go through the Rust core, and the secrets should still stay out of the JavaScript. So it's more a question of, does the trusted JavaScript process have network capability? And then what is the default policy for the network capability? Unless there's a security concern that you have, I think it makes sense for the trusted JavaScript to have network capability and for the default policy to be that it's allowed all network access." Second: "I feel like you are locking down the trusted JavaScript process too much. In my mind, it's trusted pretty much the same as the current Rust code. The Rust code is trusted a little bit more, to be fair, but the trusted JavaScript process should be close. And any changes to it or changes I have to approve, they can't be made automatically by the agent. So I'm not sure I have the same concerns that you have. if there's a bug in the trusted JavaScript code that handles approvals, how is that any different from a bug in the trusted Rust code today that handles approvals?" How the architect applies it (not the owner's words): the design is rewritten as version 3 on this basis; the trusted JavaScript is not treated as hostile, it reaches the network through the kernel, allowed by default, with secrets kept in the kernel; the card that lets the assistant reach a web address is drawn whole by the trusted side, as today. Version 3 is with its reviewer and is committed to docs/superpowers/specs once it has passed.

**2026-12-28T19:22:19Z**

2026-12-28: version 3 of the design is committed (docs/superpowers/specs/2026-12-28-trusted-side-design.md), written on the owner's words recorded in the notes above, and passed by its independent reviewer against those words (fourth look). How the architect applies them (not the owner's words): the design drops the kernel's address record, kernel-drawn address lines and the hostile-bundle test, and lists what is kept and why in its section 5. Releases unchanged: measurement in 2.6.0 (pid-kmjn), the split in 2.7.0, trusted JavaScript from 2.8.0, on-phone changes in 2.10.0; an open-ended step 5 after that moves more of the Rust core and has no ticket yet. Nothing is open for the owner: all three section 11 questions are answered. docs/architecture.md and owner decision 38 are updated to match.
