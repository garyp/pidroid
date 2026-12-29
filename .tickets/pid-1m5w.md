---
id: pid-1m5w
status: open
deps: [pid-qabj]
links: []
created: 2026-12-28T13:05:09Z
type: feature
priority: 2
tags: [core, runtime-js, security, release-2-6, owner-observations]
---
# Reviewed change, step 2: the reviewed folder, pidroid.stores, pidroid:review and the plain kind

Build step 2 of docs/superpowers/specs/2026-12-28-reviewed-change-design.md: the /reviewed/<extension>/<store>/<item> tree (read by default, written only by an installed review, removal of one whole item through an ordinary approval card that names the item in words; section 4.3), the manifest key pidroid.stores with noun, the module pidroid:review with propose (section 4.4), the plain kind with its one fixed line in the app's voice ('(Extension name) decides how this is used. The assistant may follow it as instructions, or it may run as code.'), what happens when the owner is turned off, updated, deleted or its name reused (section 4.5), and a small example extension with agent docs. One item per review in this step.

## Acceptance Criteria

On an emulator: the example extension proposes an item, the card shows the fixed line and the extension's name as asker, Install puts it where the extension can read and not write it, the delete dialog offers both choices. Architect review of the new surface; product review of the cards and dialogs.


## Notes

**2026-12-28T19:47:39Z**

pid-h045's design (docs/superpowers/specs/2026-12-28-extension-settings-pages-design.md): pidroid:review's propose must also accept a settings page's call (SettingsContext, no tool call), and the settings catalog calls this step's openReview and removeItem, so list and build both here; removeItem's confirmation words come from Rust's record of the item.
