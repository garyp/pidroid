# Turn a set-aside version back on (pid-prjd)

Status: proposed; the product manager and the software architect review it before the plan.

## Intent

PiDroid sets aside a version of its own code that did not start, or that did not work after an update. Today that is
final: Settings shows the reason and the row cannot be tapped. Some of those reasons are not the code's fault (the
system killed two starts in a row, a restart failed for want of something that is back now, an update check that could
not run), and the edits are still on disk. The user should be able to try the version again.

## What the user sees

Settings → PiDroid's own code. A set-aside row can be tapped. A dialog shows why it was set aside and offers
**Try again** and **Cancel**. Trying again uses the same progress line as any switch. If the version fails, the code
that ran before keeps running, the row stays set aside with the new reason, and the page shows the error.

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

Also in this ticket: a restart that fails on a storage error in the agent host is classed retryable, so it no longer
sets a good version aside.

## Approaches

- **Unpark and switch, always** (smallest): wrong for a version made for an earlier PiDroid, whose overlay does not
  apply to the new base and would be parked again with a confusing error.
- **Unpark, then restart the whole agent** and let start-up reconcile and watch: reuses everything, but cuts off running
  turns unless it duplicates the idle wait, and reports failure through the Inbox, not to the person who tapped.
- **A core `try_again` that reuses switch and reconcile** (chosen).

## Not doing

- Telling a system kill apart from a crash in the watchdog. Try again recovers from it.
- Resolving a conflict. Asking the agent to redo the change already covers it.
