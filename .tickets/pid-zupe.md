---
id: pid-zupe
status: open
deps: []
links: []
created: 2026-12-26T15:50:24Z
type: bug
priority: 3
tags: [runtime-js, core]
---
# Fetch a large history without outlasting the CPU slice

Follow-up to pid-b99w. A shallow clone works, but the git tool pauses only between isomorphic-git's progress callbacks. After the last one, GitPackIndex.toBuffer and the CRC loop run without a pause and grow with the object count, so a full or unshallow fetch of this repository (about 44k objects; estimated, not measured) could outlast the runtime's 2 s slice. A runtime restart or app kill during a fetch also leaves the moved refs and shallow boundary; a retried fetch works. Source: review of pid-b99w.

## Acceptance Criteria

A full fetch of garyp/pidroid completes on the device, or fails with a message that says why, leaving the repository usable.


## Notes

**2026-12-30T14:39:09Z**

Since pid-859d a clone takes the whole history of any repository without outlasting the slice (Linux, 12 million objects, on a desktop; 3 million with a slice of 500 ms), and a fetch uses the same code. Left open for the check on a device.
