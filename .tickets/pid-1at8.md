---
id: pid-1at8
status: closed
deps: [pid-2jly]
links: []
created: 2026-12-27T02:27:06Z
type: task
priority: 1
parent: pid-sov5
tags: [phase-10, design, security, release-2-5]
---
# Design request inspectors on the trusted side

Part of the trusted-side design (pid-32cv). core/pidroid-core/src/egress/push.rs reads every git push in Rust (ref commands, the pack's commits, the fast-forward proof) because only code outside the untrusted JavaScript process can hold all code to the rule. Design how such a check becomes a request inspector that runs on the trusted side instead of in the Rust kernel. Source: the architect's analysis of the git push check in the core (2026-12-27), made after the owner said: "We should be able to handle all permissions from within the extension. If not, figure out the core functionality that is missing to allow extensions to handle this themselves rather than polluting the PiDroid core with extension-specific code." Owner decision 35 applies.

## Acceptance Criteria

The trusted-side spec says how an inspector is registered, sandboxed and bounded, and how egress/push.rs moves out of the Rust kernel.


## Notes

**2026-12-27T02:38:50Z**

2026-12-27: closed as not needed. The owner had the git push check removed from Rust (pid-2qwm), which was the inspectors' only real use; Tinfoil's would need Rust to read plaintext it cannot (pid-psbi). Architect and coordinator agree.
