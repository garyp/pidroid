---
id: pid-kvg1
status: open
deps: []
links: []
created: 2026-12-15T02:44:04Z
type: chore
priority: 3
parent: pid-0bg8
tags: [tests, core]
---
# js_boot integration tests need a prefilled bytecode cache

core/pidroid-core/tests/js_boot.rs (cold_build_then_cached_boot, a_damaged_base_is_reinstalled_and_the_boot_succeeds, fresh_install_boots_from_the_prefilled_cache) fail in a session where pidroid-prefill has not run (cargo warns 'the base archive has no prefilled bytecode cache'). They are environmental, not Tinfoil-related; scripts/test.sh runs prefill first. Note it where a phase-end run needs it.

