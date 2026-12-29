---
id: pid-c1au
status: open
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


## Notes

**2026-12-29T19:51:04Z**

Guidance changed: "What a change comes with" in runtime-js/agent-docs/docs/own-code.md, and the propose_source_change description points to it. On a run.cloud emulator with the mock model, the description reaches the model request, the section reads from /resources, and grep and ticket_write work on /files/repos/pidroid. Acceptance not met: no real model was available, so no pull request was written by the assistant. Left: ask an assistant with a real model for a small own-code change (GitHub mock: docs/agent-memory/runcloud-tunnel.md) and check its pull request for a ticket, a test, examples that run and no unchecked claim.

**2026-12-29T20:24:10Z**

The repository's AGENTS.md is left unchanged although the description names it: it is not loaded into the assistant's prompt on the phone (no code under runtime-js/src or core/pidroid-core/src reads it into the prompt), so the guidance is in runtime-js/agent-docs/docs/own-code.md.

**2026-12-29T21:02:05Z**

Guidance merged in PR 417; desk trial passed. Acceptance waits for the first on-device pull request from 2.6.0 or later, checked by its reviewer against the acceptance criteria, who closes this or notes what was still missing (product manager, 2026-12-29). A real-model run through the dev variant before then counts too.
