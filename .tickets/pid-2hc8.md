---
id: pid-2hc8
status: open
deps: []
links: []
created: 2026-12-24T16:39:38Z
type: bug
priority: 3
tags: [ui, review]
---
# Stop a double tap on a link from stacking approval dialogs

Two taps before the first Gateway.openLink returns can show two dialogs from openSurfaceLink (ui/lib/shell.dart). Rust cancels the first approval, so that dialog may spin until dismissed. Found by code reading in the pid-tshl review; not reproduced.

