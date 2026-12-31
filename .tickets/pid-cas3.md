---
id: pid-cas3
status: open
deps: []
links: []
created: 2026-12-31T00:58:16Z
type: chore
priority: 3
tags: [review, release-2-8]
---
# Trim the over-built parts of the 2.6.0 work

Found by the re-review of the slow 2.6.0 work (pid-bqtr, 2026-12-31), by reading the code. Nothing here is a bug.

1. Chat search counts other matches (runtime-js/src/pidroid/conversations.ts, ui/lib/conversation/conversation_search.dart); pid-qeor only needed every match reachable. Ask the product manager whether 'More matches' without a number is enough.
2. grep merges three 'not searched' tallies with five naming caps and two path styles (runtime-js/src/builtins/fs-search/). Use one, with pid-ur1o.
3. The diff memory guard and Try again (review/diff.rs, ui/review.rs, diff_screen.dart; pid-dnwu) cannot be reached while snapshots are capped. When the caps go, consider keeping only the 'not compared' marker.
4. Dead code: the old capped diff (ext/proposal.rs diff_detail and MAX_DIFF_LINES) and Converter::bundle_of's memory-limit branch (convert.rs), each used only by tests.
5. trusted_supervisor/record.rs, ProcessFacts.kt and freeze tracking were for the dropped trial build (pid-alfp); trim to stop counts and start times at the 2.7.0 split.
6. git merge goes through three isomorphic-git patches (build-config.json mergeTree and GitIndexManager) though findMergeBase, commit and diff3 are public.
7. Markdown export guards question headings twice (runtime-js/src/export-md.ts).
8. Script rows measure text for git progress (compact_row.dart, tool_view.dart); measuring is copied three times (full_text_page.dart, trusted/skill_text.dart), only one applying system text overrides.
9. scripts/pr-checks.sh --apk: keep only if used; at least stop the build when a check fails.


## Notes

**2026-12-31T01:05:09Z**

2026-12-31, product manager, item 1: keep the count of other matches. It is built and accepted, and a number tells the user whether opening the list is worth it. Nothing to trim there.
