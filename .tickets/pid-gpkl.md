---
id: pid-gpkl
status: open
deps: []
links: []
created: 2026-12-30T09:28:18Z
type: chore
priority: 3
tags: [ux, core]
---
# Tidy edge cases in the blocked-review and carry-over wording

From review of pid-eiwy and pid-met4: (1) a review blocked by a built-in name collision found at Install says a new proposal replaces it, but the fix is a rename, so the old card stays until dismissed (ui/review.rs, ext/store.rs place). (2) own-code.md says 'bring the folder up to date and propose them again' for changes that fail on the new version, leaving out that they must be fixed first. (3) The failed carry-over notice says 'Ask the assistant to carry them over' even where the reason is that they cannot be (jsbuild/reconcile.rs). (4) A blocked update's card says can't be installed; its notification says can't be updated.

