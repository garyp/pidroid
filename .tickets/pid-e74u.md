---
id: pid-e74u
status: closed
deps: []
links: []
created: 2026-12-19T12:44:31Z
type: bug
priority: 2
tags: [tests, core, release-2-5]
---
# Fix tests/app.rs failed_js_build_retries_into_running: base-cache/ missing

core/pidroid-core/tests/app.rs failed_js_build_retries_into_running fails with 'remove base-cache/: NotFound' from common::without_prefilled_cache (tests/common/mod.rs ~L310-312), which assumes install_base() created base-cache/. Seen in a cloud session on 2026-12-19 after 'cd runtime-js && npm run build', with cargo test --features test-hooks --test app; it fails identically on 5ef163d-based commit a5012d91, so it predates the scheduling work in PR #146. Find whether the base build only sometimes prefills base-cache (e.g. a build mode or missing dist resource) and make the helper or the build consistent.

## Acceptance Criteria

The test passes in a fresh cloud checkout after the documented setup, or the helper tolerates a base without a prefilled cache.


## Notes

**2026-12-19T18:23:50Z**

2026-12-19: passes inside scripts/test.sh (which builds runtime-js/dist/base-cache first); it fails only in a bare cargo test run where base-cache/ is absent. Fix still wanted: the helper should tolerate a missing base-cache/.

**2026-12-27T21:41:14Z**

2026-12-27: base-cache/ is only there after pidroid-prefill. The helper accepts its absence.
