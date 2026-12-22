---
id: pid-q3tw
status: closed
deps: []
links: []
created: 2026-12-22T10:25:13Z
type: bug
priority: 1
tags: [android, ui, ux, owner-observations]
---
# Restore screen: system bars and keyboard cover the passphrase field; style does not match the app

Owner observation (2026-12-22, from using the app). While typing the restore passphrase the field is covered by the bar, so the user cannot see what they type. The layout also does not match the rest of the app. ui/android/app/src/main/java/app/pidroid/restore/RestoreActivity.kt builds plain views with no window-inset handling (likely cause under Android 15+ edge-to-edge; not yet reproduced).


## Notes

**2026-12-22T12:34:39Z**

Fixed: Material 3 layout with the app's colours, padded clear of system bars and keyboard. Checked on a run.cloud API 36 emulator (empty, keyboard up, checked backup). Robolectric: RestoreScreenTest. Not run: tapping Replace all data, and the export_restore journey.
