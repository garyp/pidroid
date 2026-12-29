---
id: pid-bt6s
status: in_progress
deps: []
links: []
created: 2026-12-29T00:23:13Z
type: bug
priority: 0
tags: [core, security, tests]
---
# Refuse hostile arguments in device_online

adversarial_boundary::decoders_never_panic fails on main: the device_online host function (core/pidroid-core/src/device/mod.rs, added by pid-i1eq) ignores its arguments and answers {"online":true} to hostile input. It must refuse anything but {}. CI's quick tier does not run the test.

