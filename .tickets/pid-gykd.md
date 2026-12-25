---
id: pid-gykd
status: in_progress
deps: [pid-xefg]
links: [pid-dk3l]
created: 2026-12-13T15:15:41Z
type: feature
priority: 1
parent: pid-40lr
external-ref: gh-113
tags: [phase-7, core, ux, daily-reliability]
---
# Deferred reconcile: cap retries and tell the user

After an APK update, a retryable reconcile failure defers (reconcile-deferred.json) with no cap and no signal: each start silently repeats a full candidate build and sandbox run, and while deferred the agent proposes against the base and drops the deferred generation's edits from new proposals (based_on = None). Also: ConverterKilled defers forever; install doesn't clear the deferred record; no js_status phase during the reconcile build (a silent multi-second start).
Fix (final review): cap at 3, then park with a notice; a Settings badge; a 'Checking your edits' js_status phase. The reviewer suggests doing it early in Phase 8. docs/superpowers/decisions/2026-12-12-phase7-decisions.md; core/pidroid-core/src/jsbuild/reconcile.rs.


## Notes

**2026-12-24T15:46:39Z**

Part of the 2.2.0 proposals work: an update to 2.2.0 reconciles the user's own edits.

**2026-12-24T15:50:08Z**

Reconcile has to run before pending proposals are recovered (pid-m6u3).
