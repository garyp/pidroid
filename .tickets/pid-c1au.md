---
id: pid-c1au
status: in_progress
deps: []
links: [pid-ye08, pid-38ta]
created: 2026-12-29T17:08:17Z
type: task
priority: 2
external-ref: gh-386
tags: [release-2-6, runtime-js, docs]
---
# The assistant's own-code pull requests: check claims, compile examples, add a test and a ticket

Found reviewing PR 386 (gh-386), the pull request made by PiDroid's own assistant on the owner's phone from the 2.4.0 release, 2026-12-29. The pull request stated behaviour the assistant had not checked (it said orphaned components hide a card in the chat; only the Home pin breaks, pid-38ta), included a code example that did not compile although the assistant has a tool to compile it, and came with no ticket and no test. Change the guidance the assistant gets for own-code work (the skill or prompt it follows, and AGENTS.md as it reads it on the phone): state only behaviour it has run or read in the code and say when it has not; compile and run every example with the tools it has; add or change a test with the change; search the tickets and create or reuse one (the ticket tools exist). Judge on an emulator by asking the assistant for a small own-code change and reading the pull request it makes.

## Acceptance Criteria

A pull request the assistant makes on an emulator has a ticket, a test, examples that compile, and no unchecked claim.

