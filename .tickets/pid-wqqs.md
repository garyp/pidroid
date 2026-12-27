---
id: pid-wqqs
status: closed
deps: []
links: [pid-7zpp, pid-dtdj, pid-1faf]
created: 2026-12-27T16:22:22Z
type: feature
priority: 2
parent: pid-brni
tags: [ui, ux, design, owner-observations, release-2-5]
---
# Make the conversation quieter: fold tool activity behind a summary

Owner, 2026-12-27: "for the next iteration, we might want to be even more aggressive with reducing the visual impact of the tool calls and things like that. The slim design is definitely an improvement, but still takes up too much space." He gave an example, not a fixed design: "all the tool calls in a row are collapsed into one line, and when you open it, you see the list of slim tool calls, and then you can expand individual tool calls within that to get the details." The standing principle is owner decision 37 (AGENTS.md, 'Show only what the situation needs').

Builds on the slim rows of pid-7zpp and pid-dtdj. The product manager works out what the conversation shows at each level (tool calls, scripts, thinking, tool results) and what is never folded (approvals, questions, failures, anything waiting on the user), compares the owner's grouping with alternatives, and brings the owner a recommendation with mockups.

## Acceptance Criteria

The conversation shows the chosen design, checked on an emulator and accepted by product review.


## Notes

**2026-12-27T17:16:06Z**

Owner's choice, 2026-12-27 (decision card): "Fold each run of steps". Mockup: project files, quiet-conversation/levels.png.

Product requirements:
1. A run is everything the assistant does between two pieces of its own text, or between the user's prompt and the first text: tool calls, scripts and thinking. Each run shows as one quiet line, for example '5 steps, 8 s'. The assistant's text, including text between runs, always shows.
2. While a run is in progress its line shows the current step ('Reading /files/trip/hotel.md'), not a growing list.
3. One tap opens the run to the slim rows of pid-7zpp and pid-dtdj, in order. One more tap on a row opens its arguments and result, as today. Folding removes nothing.
4. Never folded: approval cards, the assistant's questions, and anything waiting on the user. A failed or denied step stays visible under its run's line, and the line says so ('4 steps, 1 failed').
5. A run of one step may show as its slim row with no extra line, if that reads better; the implementer shows both.
6. Open or folded state is kept while the conversation is on screen. No setting for a detailed view (owner not asked for one; add only if wanted).
7. Extension-drawn tool views and render_ui surfaces the user is meant to see are content, not steps: they stay visible.
8. Check against owner decision 37.

Acceptance: emulator screenshots of a finished run folded and opened, a row opened inside it, a run in progress, a run with a failure, a run that waits on an approval, a question, two runs with text between them, and a single-step run, with the implementer's own choices.

**2026-12-27T20:34:59Z**

Review changes: the line says no duration (it would count time waiting for the user, and nothing in the feed says a run waited), so requirement 1's '8 s' is dropped. An answered ask_user question stays in view (any tool's details._keepVisible), steps with a cut notice too, and an open run stays open as steps load or arrive.

**2026-12-27T22:20:23Z**

Product accepted the feature on 2026-12-27, with two changes, made: a step with a cut notice folds with its run (it shows when opened), and a step row whose question is up reads "Waiting for you", not "Sleeping". Deferred review minors: pid-1faf.
