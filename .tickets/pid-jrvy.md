---
id: pid-jrvy
status: closed
deps: [pid-fixt]
links: [pid-fixt, pid-94ud]
created: 2026-12-29T13:12:04Z
type: feature
priority: 2
tags: [core, runtime-js, ui, ux, owner-observations, release-2-6]
---
# A question and its answer show in the chat as the assistant's and the user's words

Owner, 2026-12-29, on details._keepVisible: "It feels a bit hacky. Is there no cleaner way for the ask_user tool to accomplish this? Maybe the user's answer should be a separate entry from the tool?" Replace details._keepVisible. When the core delivers the user's answer to a tool's question (or its dismissal), it writes one display-only transcript entry holding the question and the answer, with text taken by Rust from the surface shown and the user's action. Design: docs/superpowers/specs/2026-12-29-question-and-answer-in-the-chat.md (the architect's; the full look, not the smaller version). The architect wrote the design, so a fresh reviewer checks it against docs/architecture.md before building. Part of the one waiting-on-you mechanism (pid-fixt) and built with or after it. New surface: see the design; the architect answers on the PR.

Product decisions (product manager, 2026-12-29): (1) Only questions asked by tools leave an entry, also from a script. Dialogs of commands and taps do not: the user started those, and their outcome is shown by what the command does. (2) After the answer the question shows as plain text, not the surface drawn again. (3) Questions answered before the update get no entry; they fold with their steps and show when opened. The old flag is not honoured. (4) A surface with several fields shows each as its label and value on its own line in the answer bubble. (5) A value from an obscured or secret field is never written to the transcript; the bubble shows that something was entered, not what.

## Acceptance Criteria

- An answered question shows as the assistant's text with the user's answer as their own bubble under it; neither folds; the tool call folds like any step.
- A dismissed question leaves one small centred line.
- The same for a question asked by an installed extension's tool and for one asked from a script.
- Search in Chats and search_conversations find the question and the answer.
- The model receives the answer once, in the tool's result.
- After a restart, and after a restore of Conversations alone, the question and answer are still shown.
- Several fields show as label and value, each on its own line. An obscured field's value is not in the entry the core writes: only its label and "entered" or "left empty".
- An entry of this kind written by a tool is not shown, searched or exported.
- No code names ask_user; details._keepVisible is gone from the app and the runtime.
- The plan cites the upstream points and tries the one commit on PiDroid's SQLite storage with a real tool call.


## Notes

**2026-12-29T21:37:47Z**

2026-12-29: the design is version 2 after an independent review (docs/superpowers/references/2026-12-29-question-and-answer-independent-review.md); acceptance replaced with the revised design's. Known limit: an obscured value is kept out of the entry the core writes, but it still reaches the tool, which could repeat it in its result. The forged user entry the review found is pid-94ud.

**2026-12-30T04:36:45Z**

2026-12-30: a date or time in the answer shows as 2026-12-31 14:30 (the picked time, in the phone's zone when the user answered), not the locale format the app's input shows. Design section 5 says so.

**2026-12-30T06:17:47Z**

2026-12-30: part 2 (feed, search, export, the chat's row, the flag removed) finishes it. The question is drawn as Markdown through the assistant's own SafeMarkdown, labels and values as plain text. question_from_notification passes on an emulator.
