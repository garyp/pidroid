---
id: pid-sov5
status: open
deps: [pid-8far]
links: []
created: 2026-12-07T00:00:00Z
type: epic
priority: 2
tags: [phase-10, security, owner-observations]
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

**2026-12-28T19:19:26Z**

Owner (2026-12-28), on question 2 of section 11 (network access for the trusted JavaScript), two messages in his words. First: "In general, I'm not even sure the trusted JavaScript needs to be locked down to no network access. Seeing as how it's trusted, maybe it's okay to give it network access. Do you foresee a situation where that would be a security problem? The network access should still go through the Rust core, and the secrets should still stay out of the JavaScript. So it's more a question of, does the trusted JavaScript process have network capability? And then what is the default policy for the network capability? Unless there's a security concern that you have, I think it makes sense for the trusted JavaScript to have network capability and for the default policy to be that it's allowed all network access." Second: "I feel like you are locking down the trusted JavaScript process too much. In my mind, it's trusted pretty much the same as the current Rust code. The Rust code is trusted a little bit more, to be fair, but the trusted JavaScript process should be close. And any changes to it or changes I have to approve, they can't be made automatically by the agent. So I'm not sure I have the same concerns that you have. if there's a bug in the trusted JavaScript code that handles approvals, how is that any different from a bug in the trusted Rust code today that handles approvals?" How the architect applies it (not the owner's words): the design is rewritten as version 3 on this basis; the trusted JavaScript is not treated as hostile, it reaches the network through the kernel, allowed by default, with secrets kept in the kernel; the card that lets the assistant reach a web address is drawn whole by the trusted side, as today. Version 3 is with its reviewer and is committed to docs/superpowers/specs once it has passed.

**2026-12-28T19:22:19Z**

2026-12-28: version 3 of the design is committed (docs/superpowers/specs/2026-12-28-trusted-side-design.md), written on the owner's words recorded in the notes above, and passed by its independent reviewer against those words (fourth look). How the architect applies them (not the owner's words): the design drops the kernel's address record, kernel-drawn address lines and the hostile-bundle test, and lists what is kept and why in its section 5. Releases unchanged: measurement in 2.6.0 (pid-kmjn), the split in 2.7.0, trusted JavaScript from 2.8.0, on-phone changes in 2.10.0; an open-ended step 5 after that moves more of the Rust core and has no ticket yet. Nothing is open for the owner: all three section 11 questions are answered. docs/architecture.md and owner decision 38 are updated to match.

**2026-12-29T12:39:02Z**

Owner, 2026-12-29: "for the refactor of trusted Rust to trusted JavaScript, the overall plan seems good, but I don't think we need to spread it over so many releases. I haven't seen what else you have planned for some of those releases, so let me know if there's a good reason to stretch it out. But otherwise, I would suggest that we compress that project into fewer releases." How the architect and coordinator apply it (not the owner's words; the owner was told and can still change it): preparation and the phone check in 2.6.0 (pid-ln4k, pid-alfp), the Rust split and all of permissions and review in trusted JavaScript in 2.7.0, changes from the phone in 2.8.0 (docs/superpowers/specs/2026-12-28-trusted-side-design.md section 6; reasons in docs/superpowers/specs/2026-12-29-trusted-side-fewer-releases.md). The crate split is the first change after 2.6.0 is cut, after pid-qabj and pid-fixt, since it moves the files they change. Product conditions kept: one adversarial review and one update check before 2.7.0 cover both the split and the move; the phone check comes before any slice moves; 2.6.0 stays about packages and extensions. This replaces the earlier release order in the notes above.

**2026-12-29T14:07:39Z**

2026-12-29, the architect's order after 2.6.0 was split in two (not the owner's words; relayed by the coordinator): the 2.6.0 preparation (pid-ln4k) and the phone check (pid-alfp) stay as they are. The Rust split is the first change after 2.6.0 is cut. In 2.7.0 the trusted process starts, and permission decisions and their cards move to JavaScript. Review and user jobs move after their 2.7.0 features land (settings pages, skills, reviewed change step 2), in 2.7.0 if there is time and otherwise in 2.8.0. Changes from the phone come in the release after the move is complete, so 2.8.0 or 2.9.0. The design's section 6 still shows the earlier two-release order until the architect updates it.

**2026-12-29T18:23:58Z**

2026-12-29: the trusted-side design is revised after the paper review (docs/superpowers/references/2026-12-29-trusted-side-paper-review.md, pass with changes): sections 4.1 to 4.8, section 5's rows and appendix B. To carry into the tickets when they are cut (none exists yet): (a) the 2.7.0 Rust split's ticket says its plan follows sections 4.1 to 4.8 and draws appendix B again, since pid-fixt and packages change that code first; (b) the fetch service's ticket carries finding 10 (the private-address row is wrong for addresses written as numbers, and the sockets PiDroid reserves need a row) and finding 12 (an address named by the untrusted side is fetched 'for this call' under the ordinary permission check); (c) the file service's ticket carries finding 12 for file paths; (d) the grants-in-words slice's ticket carries finding 13 (restore runs in a process where the core never starts). Section 11 of the design lists them. Nothing here is for the owner to decide and nothing changes the releases. The kernel compares spending with the limit as well as counting it; the number stays the trusted side's to set.

**2026-12-29T22:10:36Z**

2026-12-29, architect's rulings: (1) until step 2 gives it work, the idle trusted process starts only in debug and dev builds and in the owner's trial build; release builds leave out the trial's filler, so 2.6.0 users pay no memory for it (the product manager ruled the same). (2) The harness that records exchanges is not 2.6.0 preparation: it is the first task of the 2.7.0 Rust split, written against the real messages. Whoever cuts the split's ticket puts it first.

**2026-12-30T09:04:35Z**

2026-12-30: no owner's trial build. Step 2 is tested by stopping the process on the emulator, and the owner tries the 2.7.0 draft with the script in pid-alfp before it is published. The design on main says so (section 6, steps 0b and 2).

**2026-12-31T16:01:07Z**

2026-12-31, product manager: 2.7.0 scope. The split and the first trusted slices (design step 2, with pid-alfp) start now in their own thread, split into steps. They ship in 2.7.0 only if finished when the release's small groups are; otherwise 2.8.0, without holding 2.7.0. Whether 2.7.0 should wait for them is a question put to the owner, not yet answered.

**2026-12-31T16:44:05Z**

Owner, 2026-12-31: "Yes to all 3", in answer to three questions from the coordinator, of which the first was: "Can 2.7.0 ship without moving trusted code to JavaScript, if that isn't ready? You wanted that project to take fewer releases, and this could push it to 2.8.0." So the split and the first trusted slices (design step 2, with pid-alfp) start now, and 2.7.0 ships without them if they are not ready; they then go in 2.8.0. The question in the note above is answered.

**2026-12-31T16:44:28Z**

2026-12-31, the owner answered yes: 2.7.0 can ship without moving trusted code to JavaScript if that is not ready; it then moves to 2.8.0.

**2026-12-31T16:53:19Z**

2026-12-31: the findings listed in the note of 2026-12-29T18:23 are now in tickets: 10 and 12 in pid-grnp (fetch and file services), 13 in pid-hubs (permission sentences and Inbox words). Appendix B is drawn again and the table owners are named in docs/superpowers/plans/2026-12-31-trusted-side-split.md, sections 4 and 5.
