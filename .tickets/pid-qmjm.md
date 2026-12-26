---
id: pid-qmjm
status: open
deps: []
links: []
created: 2026-12-26T16:46:44Z
type: bug
priority: 3
tags: [ui, core]
---
# A source card shows an empty hash for a deleted file the APK never had

On the source approval card, deleting a file that an earlier installed change added reads 'deleted (was  in the APK <commit>)' with nothing for the hash (seen on an emulator, 2026-12-26). ui/lib/trusted/source_card.dart _fileLine; core/pidroid-core/src/jsbuild/card.rs.

