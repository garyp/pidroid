---
id: pid-50eo
status: closed
deps: []
links: []
created: 2026-12-24T10:35:07Z
type: task
priority: 3
tags: [review, ui, tooling]
---
# What's new: review minors

Deferred from the final review of pid-nrz8. (1) ui/lib/shell.dart _start: a notification route arriving while takeWhatsNew() is awaited opens the conversation and then What's new is pushed over it. (2) scripts/changelog-section.sh accepts an entry that holds only ### headings. (3) After an update What's new covers FirstBuildScreen, so a failed first build is hidden until Back. (4) No emulator run exercises the page opening after an update: scripts/emulator-release.sh --update builds n and n+1 with one versionName.


## Notes

**2026-12-24T14:43:28Z**

Closed without the work: the owner decided not to follow up on any of these (2026-12-24).

**2026-12-25T00:44:41Z**

Item 4 is covered since pid-puys: after a versionName bump, scripts/emulator-release.sh requires What's new to open when the new release goes over the last one (verified 2.1.0 to a 2.2.0 test build).
