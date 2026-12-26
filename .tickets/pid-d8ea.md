---
id: pid-d8ea
status: open
deps: []
links: []
created: 2026-12-26T15:34:27Z
type: bug
priority: 3
tags: [ui]
---
# Fix the stray 'Apache License' entries at the top of the licenses page

The Third-party notices page opens with entries named by lines of the Apache license text ('', 'Apache License', 'Version 2.0, January 2004', the URL). They come from Flutter's own assets/flutter_assets/NOTICES.Z, where one pub package's LICENSE file is read as a list of package names; the 2.1.0 release APK has the same. Seen on a run.cloud emulator on 2026-12-26.


## Notes

**2026-12-26T23:35:14Z**

Cause found (2026-12-26, 2.3.0 release testing): a2ui_flutter 0.8.0's LICENSE starts with a blank line, so Flutter's NOTICES.Z gives it an empty entry and reads the license heading lines as package names.
