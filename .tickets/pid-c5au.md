---
id: pid-c5au
status: in_progress
deps: [pid-qabj]
links: [pid-9r3c, pid-8jj4, pid-im2s]
created: 2026-12-28T13:05:09Z
type: task
priority: 3
tags: [core, owner-observations, release-2-6]
---
# Reviewed change, step 3: move PiDroid's own-code proposals onto the shared review

Build step 3 of docs/superpowers/specs/2026-12-28-reviewed-change-design.md: the own-code kind (section 5), with propose_source_change on the shared review and the build and start-up check, watchdog, fallback and set-aside handling unchanged. The riskiest move for the least gain, so it comes last and is needed only before PiDroid's own packages (pid-m75h).

## Acceptance Criteria

The own-code journeys pass unchanged on the shared review, and an update keeps or withdraws a waiting source proposal with a notice.


## Notes

**2026-12-29T21:37:47Z**

2026-12-29: the reviewed-change design's limits amendment is revised after a fresh review (docs/superpowers/references/2026-12-29-reviewed-change-limits-amendment-review.md), item 7: own code keeps its snapshot in js/git and today's size caps until those paths stream (pid-8jj4); own-code review rows follow the Extensions part of a restore; a kind decides its own resume; waiting own-code rows from 2.5.0 are withdrawn with the 'base changed' notice; leftover storage is pid-im2s. The amendment no longer waits for a reviewer.

**2026-12-30T03:57:11Z**

The own-code approval card still cuts diffs at 3,000 lines; when it moves to the shared review card it uses the paged diff (review/diff.rs) so nothing is cut (product manager, 2026-12-30).

**2026-12-30T04:00:10Z**

Built on claude/project-thread-26u800; emulator journeys (plan Task 5), screenshots and code review still to do before closing.

**2026-12-30T05:08:10Z**

The own-code card also still cuts commit messages (20 messages, 200 characters each; core/pidroid-core/src/jsbuild/card.rs). pid-c4ex leaves that to this ticket: the shared review card should show them whole or say what is left out.

**2026-12-30T06:00:54Z**

From pid-c4ex: core/jsbuild/card.rs still cuts without saying so (MAX_PATH_CHARS, MAX_SMOKE_DETAIL_CHARS, MAX_MESSAGE_CHARS; proposal.rs MAX_MESSAGES commit messages). pid-c4ex leaves these to this work, or they need a follow-up ticket.

**2026-12-30T07:26:40Z**

Emulator (2026-12-30): own-code journeys pass on the shared review; an update from a v2.5.0 debug build with a waiting proposal drops it with the notice. Screenshots in /mnt/project-files/own-code-review-card-2.6.0/. Code review and product acceptance are still to do.
