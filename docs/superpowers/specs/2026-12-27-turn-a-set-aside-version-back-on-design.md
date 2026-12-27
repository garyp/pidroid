# Turn a set-aside version back on (pid-prjd)

Status: reviewed by the product manager and the software architect (2026-12-27); their points are folded in.

## Intent

PiDroid sets aside a version of its own code that did not start, or that did not work after an update. Today that is
final: Settings shows the reason and the row cannot be tapped. Some of those reasons are not the code's fault (the
system killed two starts in a row, a restart failed for want of something that is back now, an update check that could
not run), and the edits are still on disk. The user should be able to try the version again.

## What the user sees

Settings → PiDroid's own code.

- A set-aside row can be tapped. A dialog shows why it was set aside, says that PiDroid restarts its own code on this
  version and goes back to the current one if it does not start, and offers **Try again** and **Cancel**. While it
  runs, the row says so and taps do nothing. If it fails, the code that ran before keeps running, the row stays set
  aside with the reason, and the page shows the error.
- A version an update replaced did not fail, so it offers no Try again and cannot be tapped. Its row says what became
  of it: "Carried forward into version 5", "All of its changes are now part of PiDroid", or "Its changes were carried
  over; none of them is to PiDroid's own code".

## How

One core entry point, `jsbuild::try_again(env, id)`, beside `set_generation`, called only from the trusted UI.

1. **A version that fits the installed app** (same shipped commit, overlay validates against the base; the watchdog and
   failed-restart cases): remove its `parked` marker, forget its boot count (`boot.json`), then switch to it as
   `set_generation` does. A restart that fails parks it again and goes back. A crash that takes the process down is
   counted by the watchdog from the next start, as for any version.
2. **A version made for an earlier PiDroid** (the update cases): run the same replay and check an update runs
   (`reconcile::reconcile`) against the installed base, with the version still set aside and the running code untouched.
   - Passes: written as a new generation and switched to, exactly as after an update (`reconcile::persist`).
   - Conflicts or fails: the marker is rewritten with the new reason; the page shows it. No Inbox item, since the user
     is looking at the result.
   - Could not run (storage, converter killed): nothing changes; the page says to try again later.
3. **No agent running** (the agent failed to start): case 1 changes only the disk, and the next start boots it. Case 2
   changes only the disk too: unpark and make it active, and the next start's reconciliation checks it.

No stored format changes: the marker is removed or rewritten.

The same replay path serves a plain tap on a version that is not set aside but was made for an earlier PiDroid:
applying its overlay to the new base as it is would fail and set it aside.

Telling a replaced version apart needs no new data: the reasons reconciliation writes are PiDroid's own fixed texts,
which earlier releases' data holds too. The texts and the function that reads them back live together in `jsbuild`.

## Boundaries

- Only the trusted UI reaches `try_again`, on the user's tap; no host function does. The id is checked against the
  listed versions, and a replaced or unknown one is refused.
- It holds the same lock as `set_generation` and an install (`InstallEnv::lock`), and `boot_lock` with no agent, so no
  two writers of versions run at once. That is why `pid-wixh` (the store's own lock is per handle) need not come first.
- With no agent, a retried version that fails again is set aside at the next start, which runs the original code.
  Every version stays on disk, and the original code always boots.
- `agent.rs` only wires the evaluator in; the logic is in `jsbuild`.

A restart that fails on a storage error in the agent host is classed retryable, so it no longer sets a good version
aside. It is a commit of its own with its own test.

## Approaches

- **Unpark and switch, always** (smallest): wrong for a version made for an earlier PiDroid, whose overlay does not
  apply to the new base and would be parked again with a confusing error.
- **Unpark, then restart the whole agent** and let start-up reconcile and watch: reuses everything, but cuts off running
  turns unless it duplicates the idle wait, and reports failure through the Inbox, not to the person who tapped.
- **A core `try_again` that reuses switch and reconcile** (chosen).

## Not doing

- Telling a system kill apart from a crash in the watchdog. Try again recovers from it.
- Resolving a conflict. Asking the agent to redo the change already covers it.
