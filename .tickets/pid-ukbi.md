---
id: pid-ukbi
status: open
deps: []
links: []
created: 2026-12-30T03:40:13Z
type: bug
priority: 3
tags: [core, ui]
---
# Version history does not label an added symlink or executable file

jsbuild/history.rs: an added file has no mode note, so a new symlink shows as a plain file whose one line is the target, and a new executable's mode is not shown. (Code review of pid-vzsn step 2.)

