---
id: pid-ln4k
status: in_progress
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

