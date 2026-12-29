---
id: pid-0q79
status: open
deps: [pid-1l8y, pid-fics, pid-omnu, pid-oto7, pid-i732]
links: []
created: 2026-12-28T12:56:21Z
type: feature
priority: 2
parent: pid-8far
tags: [core, runtime-js, ui, owner-observations, release-2-7]
---
# Ship built-in extensions as installed ones you can turn off or replace

Owner, 2026-12-28: 'Yes I should be able to turn off and upgrade/replace built-in extensions'. A read-only shipped layer of the extension store; turn off, replace, go back and fall back; move the dependency-free built-ins, tickets and tinfoil, each keeping its name, with an upgrade test from the last release. Design: docs/superpowers/specs/2026-12-28-packages-on-the-phone-design.md, section 4.4.

## Acceptance Criteria

The harness names none of the moved extensions; each can be turned off and replaced and works offline from install.


## Notes

**2026-12-28T23:24:06Z**

From pid-omnu: tickets now uses only pidroid modules for its permissions, but is not in build-config.json publicBuiltins because lib/format.ts and lib/validate.ts import the npm package yaml, which the public-import check refuses. calendar and device are listed.
