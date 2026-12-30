# Skill text: a preview that does not scroll, and a reader for all of it (pid-jcjc)

The skill card, the skill review page and the package review show `SKILL.md` (and a package's prompts) in a
height-capped box that scrolls on its own, so a swipe over it does not move the page.

## Design

- **Preview.** At most 12 lines of plain text in the agent frame, cut with an ellipsis, with no scrollable of its own.
  **Show all** stands under it when something is cut, and opens the whole text on a screen of its own.
- **Reader.** The paged diff's screen and spool (`review/diff.rs`, `DiffScreen`): a spool of a text is its lines as
  `context` rows with no mark, split and cleaned as a diff's rows are. `UiDiffOf.path`, on a skill or package kind,
  asks for that text in place of a diff: `SKILL.md` (`skill_proposal`, `skill_import`) or `skills/<name>` and
  `prompts/<name>` (`package_import`). A separate chunk call would repeat the screen, the paging and the digest check;
  a diff against nothing would show marks and headers, which is not the file.
- **What Rust sends.** `UiTextPreview { text, more, digest }` replaces `skill_md` + `skill_md_more_bytes` and the
  package's whole texts. `text` is at most 4 KiB, which keeps a waiting card (sent again on every change) small; 12
  lines of a tablet in landscape are under that. `digest` names the whole text, so a replaced one is refused.
- **Stored rows.** The preview is not stored (`serde(skip)`, as the diff preview): each start makes it from the stored
  files. A 2.5.0 row's `skill_md` keys are ignored. No migration.
- **Diff boxes.** The diff preview on the skill card and the review page sits in the same scrolling box. It loses the
  cap, as the extension review card's diff has none: it is at most 40 rows, with **Show all** for the rest.
- Answering is unchanged: the same buttons, arming at the card's end, and the two taps for unreadable files.

## New surface

`UiTextPreview`, the `package_import` kind and the text meaning of `UiDiffOf.path`: the app's own bridge, not
extension surface. No new host function, permission or stored format.

## Steps (tests first)

1. Rust: text spool; preview fields; text reads for proposal, review of a folder, import and package.
2. Dart: the preview widget; the three screens; the diff boxes.
