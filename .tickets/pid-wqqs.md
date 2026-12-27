---
id: pid-wqqs
status: open
deps: []
links: [pid-7zpp, pid-dtdj]
created: 2026-12-27T16:22:22Z
type: feature
priority: 2
parent: pid-brni
tags: [ui, ux, design, owner, owner-observations, release-2-5]
---
# Make the conversation quieter: fold tool activity behind a summary

Owner, 2026-12-27: "for the next iteration, we might want to be even more aggressive with reducing the visual impact of the tool calls and things like that. The slim design is definitely an improvement, but still takes up too much space." He gave an example, not a fixed design: "all the tool calls in a row are collapsed into one line, and when you open it, you see the list of slim tool calls, and then you can expand individual tool calls within that to get the details." The standing principle is owner decision 37 (AGENTS.md, 'Show only what the situation needs').

Builds on the slim rows of pid-7zpp and pid-dtdj. The product manager works out what the conversation shows at each level (tool calls, scripts, thinking, tool results) and what is never folded (approvals, questions, failures, anything waiting on the user), compares the owner's grouping with alternatives, and brings the owner a recommendation with mockups. DO NOT BUILD until the owner agrees to a design.

## Acceptance Criteria

The owner has chosen a design; then the conversation shows it, checked on an emulator and accepted by product review.

