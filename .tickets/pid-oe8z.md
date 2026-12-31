---
id: pid-oe8z
status: open
deps: [pid-h045]
links: [pid-lcma]
created: 2026-12-28T19:47:39Z
type: feature
priority: 3
tags: [core, ui, security, owner-observations, release-2-8]
---
# Open user jobs to extensions through app-drawn forms

Build step 3 of docs/superpowers/specs/2026-12-28-extension-settings-pages-design.md (section 5.5): the askAddress and askFile functions of the settings catalog, each starting a user job that runs the extension's handler. Skills as an extension (pid-a55s) needs it for install from git and import.

## Acceptance Criteria

On an emulator, an extension's settings page fetches from a typed address with no approval card, the job reaching only that address and its staging folder; a saved sign-in is used only when ticked.

