# Trusted side: the shortest release plan I would stand behind

Software architect, 2026-12-29. An answer to the owner's request to compress the project. The design
(`docs/superpowers/specs/2026-12-28-trusted-side-design.md`) and the tickets are unchanged until the owner agrees.
This is judgment from the design and the code I have read; nothing was run.

## Short answer

Two releases, as the coordinator proposed, plus preparation during 2.6.0:

| When | What | Was |
|---|---|---|
| During 2.6.0, not shipped as a feature | The idle trusted process, the phone check, the recording harness, the paper review | part of 2.8.0 |
| 2.7.0 | The split in Rust, the trusted JavaScript process, and all of permissions and review moved to it (steps 1, 2, 3) | 2.7.0, 2.8.0, 2.9.0 |
| 2.8.0 | Changing the trusted side from the phone (step 4) | 2.10.0 |
| After | More of the core follows as ordinary work (step 5) | same |

Four releases become two. The steps keep their order; they merge one after another on main.

I had spread them out from caution, not from a dependency. Two of the three boundaries had no reason that a test or
a phone check on a development build cannot cover as well.

## The one boundary I keep, and why

**Between "all policy runs in trusted JavaScript" (2.7.0) and "it can be changed on the phone" (2.8.0).**

- A risk that shows only in real use. Once every approval is decided in a separate process, a process that Android
  stops in the background means requests are refused (no answer is a refusal, by design). The phone check finds the
  common case; days of ordinary use find the rest. I want that settled before the same code also becomes something
  the phone can replace, so that a fault has one possible cause, not two.
- Step 4 is new security surface of a different kind (a key on the phone, a signed list of changes, builds of trusted
  code on the device). It has its own adversarial review. Sharing a release with the review of the process itself
  would put two large security reviews on one release.
- It depends on step 3 only loosely, so its design and most of its build can run during 2.7.0. Only the merge waits.

If the owner prefers one release, step 4 can go into 2.7.0 too. Nothing technical forbids it. It makes 2.7.0 very
large and removes the period of real use. I would not choose it, but I would not call it wrong.

## The boundaries I drop, and why they were weak

- **Split in Rust, then a release, then JavaScript.** The reason was to tell a fault in the split from a fault in the
  translation. The recorded exchanges do that in tests: the Rust half is recorded, and each JavaScript slice must
  reproduce the recording before its Rust is deleted.
- **First slices, then a release, then the rest.** The reason was the phone: does Android keep the process alive, and
  is memory acceptable (22.6 MiB measured on the emulator against a limit of 20). Both are answered by a development
  build on the owner's phone. No release is needed for that.

Compressing also removes work: release data must survive updates, so each release that changes how the policy
database is owned needs its own migration and upgrade check. Two releases mean one such migration, not three.

## A safety valve inside 2.7.0

The design already moves policy in slices, each deleting its Rust when the JavaScript passes the recordings, behind
one interface. So main is shippable after every slice. If 2.7.0 has to be cut before the last slice (a fix that
cannot wait, or a slice that fights back), it ships with some policy in Rust and some in JavaScript, and the rest
follows in the next release. The plan does not bet the release on finishing.

## What can start during 2.6.0 without colliding

The review card (pid-qabj), "waiting on you" (pid-fixt) and packages (pid-8far) all change the approval and review
code and the policy database. So:

- **Can start now, in new files:**
  - The kernel starting a confined, signed JavaScript process that does nothing yet. It reuses how code mode starts
    its script process.
  - Signing the trusted bundle in the release workflow.
  - The recording harness (test only).
  - The paper review of the interface and of the kept restrictions.
- **Must wait until pid-qabj and pid-fixt are merged:** the split into two crates. It moves most files of the core's
  policy code, so it collides with everything that touches them. Best done as the first change after 2.6.0 is cut,
  quickly, with other threads told to hold changes to those files for those days.
- **Should wait for the split:** moving any slice.

## The phone check and the security reviews

| What | Needs | When |
|---|---|---|
| Phone check (pid-alfp) | The owner installs a development build with the idle process and uses the phone normally for a day or two. The build counts how often Android stopped the process and its memory. One specific on-device test, as the release rule allows. | During 2.6.0, as soon as the idle process exists. Before any slice moves. |
| Paper review | A reviewer who did not write the design reads the interface and the kept restrictions. | During 2.6.0. |
| Adversarial review of the trusted process | One review of the finished whole (was two, one per release): hostile request fields, a card that says one thing and grants another, no path to a secret, the process killed or hung. | Before 2.7.0 is cut. Start it when the last slice is in review, not at the cut. |
| Adversarial review of phone changes | Forged, replayed, reordered or downgraded changes; the build and load checks. | Before 2.8.0 is cut. |

If the phone check fails (Android stops the process often, or memory is too high), the plan changes before any
policy has moved. That is the main reason to do it in 2.6.0.

## What compressing really risks

1. **2.7.0 is large and long.** For weeks main holds a half-moved trusted side. The safety valve above makes that
   shippable, but a fix release in that period ships whatever has moved.
2. **Less real use per stage.** A fault found after 2.7.0 could come from the split, the process or a translation.
   The recordings narrow it; they do not cover what was never recorded.
3. **One adversarial review covers more.** It needs more time, and it comes late. Starting it before the last slice
   helps.
4. **Other work in 2.7.0 that touches permissions, approval cards or review is built on moving ground.** It either
   waits for its slice to move or is written twice. The Product manager should keep such features out of 2.7.0, or
   schedule them after the slice they touch.
5. **Estimating.** I have not sized the slices. If the move is much larger than expected, the safety valve turns the
   plan back into three releases without harm.
