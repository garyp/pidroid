---
id: pid-jlvo
status: closed
deps: []
links: []
created: 2026-12-26T09:09:39Z
type: feature
priority: 2
tags: [runtime-js, core, design, owner-observations, release-2-5]
---
# Define a PiDroid extension as an object that the harness registers

Owner, 2026-12-26 (dictated; 'PyDurable' is Pi Durable, 'PyDroid' is PiDroid, 'coding agent' is pi-coding-agent, 'from your headers' is 'from your harness'): 'I've been thinking about how we added some of the functionality in phase 8 by allowing an extension to define commands and things like that, using the style of coding agent, where it just calls a top-level define command function. I like the approach taken by PyDurable instead, where an extension, you call define extension to define an extension that returns an object, and you have to explicitly register it from your headers. I think we should follow the same pattern for PyDroid extensions, so that there's a PyDroid define extension function, and then that just returns an object, and that can be registered by the harness. And there's an open question of how PyDroid extensions relate to PyDurable extensions. My hunch is that a PyDroid extension should wrap a PyDurable extension, so it can allow you to define everything in the PyDurable extension plus additional stuff, and internally it creates the PyDurable extension. Or alternatively, maybe you define the PyDurable extension as an object and pass it into the PyDroid define extension call. So either way, I do want the explicit registration and a separate extension object. So add a ticket work, and also to write down the questions I posed.'

Today the PiDroid additions from Phase 8 take effect as side effects while an extension's module loads: registerCommand, onAction, setSlot and updateSlot from pidroid:ui (runtime-js/agent-docs/docs/extension-ui.md; docs/superpowers/specs/2026-12-17-pidroid-v2-phase8-extension-surfaces-design.md).

## Decided by the owner

- There is a PiDroid define-extension function. It returns an extension object and does nothing else.
- The harness registers that object explicitly. Top-level calls with side effects, such as registerCommand, go away.

## Open questions

Owner's:
1. How do PiDroid extensions relate to Pi Durable extensions?
2. Option A (the owner's hunch): a PiDroid extension wraps a Pi Durable one. Everything is defined in one place, the Pi Durable parts plus the PiDroid extras, and it creates the Pi Durable extension internally.
3. Option B: the Pi Durable extension is defined as an object and passed into the PiDroid define-extension call.

Coordinator's:
4. How do extensions already installed, or written in the current style, move over?

## How to run it

Design first; nothing is built before the architect (thread 'Set architecture rules for new work') has reviewed the design and the owner has answered the open questions. Check the current Pi Durable extension API upstream before designing (AGENTS.md, 'Check upstream before building'), and owner decision 35 (extensions stand alone). The design covers the built-in extensions, the agent's extension docs and test sandbox, and the data-compatibility rule for extensions installed on the last release.

Not part of 2.3.0, which holds only work that needs little design discussion. The design can be written while 2.3.0 is built, and the change itself is a candidate to lead the release after it. Other 2.3.0 extension work (pid-mbyo, pid-gbuu, pid-adkm, pid-8ljx) does not wait for this: it changes behaviour inside extensions, not how one is declared.

## Acceptance Criteria

A design, reviewed by the architect and with the owner's answers to the open questions recorded, says how a PiDroid extension is defined as an object and registered by the harness, how it relates to a Pi Durable extension, and how existing extensions move over. Building it is planned from that design.


## Notes

**2026-12-26T09:11:04Z**

Owner, 2026-12-26, answering open question 4: 'I'm ok requiring a refactor of existing extensions. No need for supporting the older style.' Decided: once the new style ships, the old style is not supported. Existing extensions, the built-in ones included, are refactored to the new style; there is no compatibility layer. Coordinator's suggestion, not the owner's: when an installed old-style extension cannot load after the update, the app shows a clear notice that names it and says it must be rewritten for the new style. The release notes name the break (AGENTS.md, Data compatibility: a breaking change is said in the release notes).

**2026-12-27T19:45:38Z**

Architect's survey (pid-a2ta, section 3): decide here whether status-line is an extension with a declared slot or core.

**2026-12-27T22:33:00Z**

Owner, 2026-12-27, on the decision card 'Should a PiDroid extension wrap the Pi Durable one, or take it?': chose 'Wrap it'. Design: docs/superpowers/specs/2026-12-27-extension-objects-design.md (reviewed by architect and product manager). Its reading that tool-only plain Pi Durable extensions keep working was told to the owner, who can widen the break. Build: pid-w3eh.
