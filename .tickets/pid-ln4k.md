---
id: pid-ln4k
status: closed
deps: []
links: []
created: 2026-12-29T12:39:02Z
type: task
priority: 2
parent: pid-sov5
tags: [phase-10, core, android, security, owner-observations, release-2-6]
---
# Trusted side, preparation: an idle signed trusted process, bundle signing, the recording harness and the paper review

docs/superpowers/specs/2026-12-28-trusted-side-design.md section 6 step 0b and section 8. In new files, during 2.6.0: the kernel starts a confined, signed JavaScript process that does nothing yet; the release workflow signs the trusted bundle; the harness that records exchanges, for checking each slice later; and the paper review of the interface and the kept restrictions of section 5 by a reviewer who did not write them. The process's design goes to the software architect before it is built. The phone check (pid-alfp) runs on a build with this idle process.

## Acceptance Criteria

The idle process runs signed in a development build, the release workflow signs the bundle, exchanges can be recorded, and the paper review has passed.


## Notes

**2026-12-29T18:18:00Z**

2026-12-29, architect's ruling: no separate bundle signing. The trusted bundle is embedded in the APK, whose signature covers it, and the core loads it only from there, never from a copy in app data; a second signature comes only with step 4 (changes from the phone, with the phone's key). So 'the release workflow signs the trusted bundle' in this ticket's text and acceptance is dropped as not needed (docs/superpowers/specs/2026-12-28-trusted-side-design.md section 6, rows 0b and 2). Product ruling: the owner's trial build for pid-alfp is a release-signed APK from the v2.5.0 tag plus only this work, installed over his app, with a trial version name; the manual release-workflow run needs his yes, asked once through the coordinator when the build is ready.

**2026-12-29T22:10:05Z**

2026-12-29, Product manager: on main the idle trusted process starts only in debug and dev builds until step 2 gives it work. In a 2.6.0 release build it does not start and Diagnostics shows no trusted-process section or empty heading. Release packaging must stay covered until then: the bundle is still built into the release APK, or a test catches it breaking (if that costs more than a small check, tell the architect and the Product manager). Updating from the trial build to 2.6.0 is an ordinary update; the PR says whether the trial's process-record.json is removed or left.

**2026-12-29T22:10:36Z**

2026-12-29, architect's ruling: the recording harness is out of this ticket's scope; it is the first task of the 2.7.0 split (note on pid-sov5). The idle process starts only in debug and dev builds and the trial build. This ticket is then: the idle trusted process, the trial build for pid-alfp, and the paper review (done).

**2026-12-29T23:20:00Z**

2026-12-29: the idle process is ported to main. A release build does not start it, leaves out the filler, shows nothing in Diagnostics or the bug report, and leaves a trial build's process-record.json in place; scripts/release-check.sh checks the bundle is still in the release library. Signing stays dropped (see above).

**2026-12-29T23:58:49Z**

Done in PR 432: idle process on main (debug and dev builds), paper review passed; signing and the recording harness dropped or moved by the architect's rulings. The owner's trial build for the phone check (pid-alfp) is on branch claude/trusted-trial-2.5.0, not yet pushed, with a bundle in the project files (pid-ln4k/trial.bundle), waiting for their yes to the release-workflow run.

**2026-12-30T09:04:35Z**

2026-12-30: the trial build and branch claude/trusted-trial-2.5.0 are dropped; no yes is awaited from the owner. See pid-alfp.
