# Diffs of any length, step 3: the skill diffs

Ticket pid-vzsn. Design: `docs/superpowers/specs/2026-12-29-diffs-of-any-length.md`. The skill proposal card and the
Skills review page move from the capped string diff to the paged diff. Own-code cards stay as they are, so
`diff_detail` and `MAX_DIFF_*` stay; the `source_diff` wrapper goes.

1. `UiSkillProposal` and `UiSkillReview` drop their diff strings and cut counts for `preview`, `diff_rows`,
   `diff_digest` and `diff_unreadable`, as `UiReview` has them. The new proposal fields have serde defaults; the old
   stored ones are left unread.
2. `skills/diff.rs`: what each of the two compares, made with the extension card's `card_diff`, and the spool of a
   proposal or an import by id. A proposal's spool that no longer compares the same refuses the call and puts the new
   diff on the card. An import's is refused, as Turn on would be.
3. Stored proposals are compared again at a start on a blocking thread, and a card is listed once it has its diff.
4. `UiDiffOf` gets the kinds `skill_proposal` and `skill_import`.
5. Spools are removed when a proposal is answered or replaced and when a staged import is taken or dropped.
6. Flutter: both show the preview, **Show all** (`DiffScreen`), and the "Install without seeing N files" second tap
   only when a file cannot be shown.

Answering is as before: a skill proposal is answered by its id, which names the files Add writes but not the installed
files they were compared with. A fetched skill's Turn on is refused when the installed files changed.

No new dependency. New surface (trusted UI only): the two `UiDiffOf` kinds and the changed fields.

Tests first: `tests/skills_propose.rs`, `tests/skills_git.rs`, `ui/test/skill_card_test.dart`,
`ui/test/skills_git_test.dart`.
