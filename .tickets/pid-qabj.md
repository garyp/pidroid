---
id: pid-qabj
status: in_progress
deps: [pid-brni]
links: [pid-fixt]
created: 2026-12-28T13:05:09Z
type: feature
priority: 1
tags: [core, ui, security, release-2-6, owner-observations]
---
# Reviewed change, step 1: one review with its states, card and answer, and the extension kind

Build step 1 of docs/superpowers/specs/2026-12-28-reviewed-change-design.md (section 10): the reviews table with the stored states (preparing, waiting, applying, ended; section 4.1), the one card and one answer call (section 4.2), the kind interface (prepare, describe, apply) and the extension kind (section 5), with propose_extension moved onto it and waiting extension proposals from the last release migrated by rebuilding their cards (section 7). New work the user sees: a dismissed review tells the assistant; a failed apply returns the card to waiting with the reason, and 'try again' only where it can help. Packages for extensions (pid-8far) wait for this. Starts after 2.5.0. Product requirements: the note of 2026-12-28 on pid-btix.

## Acceptance Criteria

On an emulator: installing and updating an extension through the new card looks and behaves as before except where the spec changes it; Dismiss reaches the assistant; an update from the last release keeps a waiting extension proposal or withdraws it with a notice. Architect review of the new surface (spec section 8); product review of the card.


## Notes

**2026-12-28T19:43:00Z**

2026-12-28: starts now, during 2.5.0, since its design is approved and the package store (pid-u2z3) waits on it. It stays in 2.6.0: on the architect's advice it merges only after 2.5.0 is cut, because a release would freeze its new storage format before packages have tested it.
