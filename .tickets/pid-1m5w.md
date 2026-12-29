---
id: pid-1m5w
status: open
deps: [pid-qabj]
links: []
created: 2026-12-28T13:05:09Z
type: feature
priority: 2
tags: [core, runtime-js, security, owner-observations, release-2-7]
---
# Reviewed change, step 2: the reviewed folder, pidroid.stores, pidroid:review and the plain kind

Build step 2 of docs/superpowers/specs/2026-12-28-reviewed-change-design.md: the /reviewed/<extension>/<store>/<item> tree (read by default, written only by an installed review, removal of one whole item through an ordinary approval card that names the item in words; section 4.3), the manifest key pidroid.stores with noun, the module pidroid:review with propose (section 4.4), the plain kind with its one fixed line in the app's voice ('(Extension name) decides how this is used. The assistant may follow it as instructions, or it may run as code.'), what happens when the owner is turned off, updated, deleted or its name reused (section 4.5), and a small example extension with agent docs. One item per review in this step.

## Acceptance Criteria

On an emulator: the example extension proposes an item, the card shows the fixed line and the extension's name as asker, Install puts it where the extension can read and not write it, the delete dialog offers both choices. Architect review of the new surface; product review of the cards and dialogs.


## Notes

**2026-12-28T19:47:39Z**

pid-h045's design (docs/superpowers/specs/2026-12-28-extension-settings-pages-design.md): pidroid:review's propose must also accept a settings page's call (SettingsContext, no tool call), and the settings catalog calls this step's openReview and removeItem, so list and build both here; removeItem's confirmation words come from Rust's record of the item.

**2026-12-29T13:49:26Z**

2026-12-29, owner decision 40 (limits come from the environment). docs/superpowers/specs/2026-12-29-limits-from-the-environment.md section 4 finds that this design does not meet it in places, and the architect changes the design text before the steps that build them, once the limits audit brings today's numbers: the snapshot sizes of 2 MiB (extension) and 4 MiB (skill) go; store the snapshot as files and page the diff, building on pid-vzsn (review diffs of any length). The cap on waiting reviews per owner stays as a guard on the user's attention, with its number and reason stated. Applies to pid-qabj's card too.

**2026-12-29T13:55:12Z**

2026-12-29: docs/superpowers/specs/2026-12-28-reviewed-change-design.md has an amendment for owner decision 40 (its last section): a snapshot is stored as files and the card pages; the 2 MiB and 4 MiB sizes, file counts and depth go, by the plain kind (pid-c5au) at the latest. It needs a fresh reviewer before it is built. Product: 'this change is very large' is said on the card and the user decides.
