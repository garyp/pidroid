---
id: pid-g4yv
status: closed
deps: []
links: [pid-17pe]
created: 2026-12-29T12:36:42Z
type: feature
priority: 2
tags: [runtime-js, core, design, owner-observations, release-2-6]
---
# Date, Intl and Temporal know the phone's time zone; then remove or shrink pidroid:time

Owner decision 39: time is fully covered by web standards. docs/superpowers/specs/2026-12-29-extension-api-choice.md section 5 item 2: give the engine the phone's zone and its rules, and update them when the zone changes. Start with Date's local methods and Intl.DateTimeFormat().resolvedOptions().timeZone, which date libraries from npm rely on; then decide on Temporal (check whether the bundled QuickJS has it, and the size of a polyfill). Then remove pidroid:time or cut it to what the standards lack, with a migration note for extensions and a line in the release notes. Needs a design first. Check that a replayed run still sees the same time (api.now() is the rule for durable code). Matters for the packages work (pid-8far): npm date libraries expect these to be right.

## Acceptance Criteria

A design; then Date and Intl report the phone's zone on an emulator, a zone change is picked up, and pidroid:time is removed or reduced with a migration note.


## Notes

**2026-12-29T14:06:05Z**

2026-12-29: stays in 2.6.0 with the packages work (owner moved npm packages into 2.6.0). The part that must ship with packages is Date's local methods and Intl reporting the phone's zone, since date libraries from npm would otherwise silently use UTC. Removing or shrinking pidroid:time may follow in 2.7.0.

**2026-12-30T04:15:39Z**

2026-12-30: Date was already in the phone's zone (measured); only Intl was wrong, now fixed and checked on an emulator, including a zone change. pidroid:time stays for resolve(local, zone); removing it, with Temporal, is pid-17pe.
