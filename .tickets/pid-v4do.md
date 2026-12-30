---
id: pid-v4do
status: open
deps: []
links: [pid-rc6y]
created: 2026-12-30T22:12:32Z
type: bug
priority: 3
tags: [runtime-js]
---
# A file handle opened in place keeps writing to the old file after writeFile replaces it

vfs_write puts new content in a new file (pid-rc6y), so a handle opened on the disk mounts with a, r+ or w before a writeFile of the same path stays on the replaced file: what it writes afterwards is lost without an error. Node's writeFile truncates the same file, and the handle's writes show in it. Reading code only; also already so for writeFile past MAX_CALL_BYTES.

## Acceptance Criteria

Writes through a handle open in place are in the file after a writeFile of the same path, as in Node, or the difference is documented for extensions.

