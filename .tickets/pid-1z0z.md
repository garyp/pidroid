---
id: pid-1z0z
status: closed
deps: []
links: []
created: 2026-12-26T14:40:49Z
type: chore
priority: 2
tags: [tooling]
---
# Cut the Actions minutes and time of the release build

The 2.2.0 draft build (Release run 51928608962, 2026-12-26) took 85 minutes, 73 of them in Build; 2.1.0's took 77. The log shows no Rust or mise cache was found, and the Rust code compiled in three release builds of about 26, 15 and 11 minutes (host tools, prefill, then the device library). The Actions budget is small. Find why the caches missed (for example eviction by the per-PR caches ci.yml saves, or releases being more than 7 days apart; not verified) and whether the host builds can be shared or built faster, without changing what ships.

## Acceptance Criteria

The cause of the cold build is recorded, and either the build is measurably shorter or a note says why it can't be.


## Notes

**2026-12-26T15:53:25Z**

Cause (from the run logs; the cache API is refused in cloud sessions, so eviction is inferred): the release's Rust and mise caches were saved on main and gone two days later, while each PR run saved up to ~4.4 GB of the repository's 10 GB. PR checks no longer save the mise caches. The host tools (bundler and prefill) build in debug: locally, cold, 4.9 min instead of 12.6, with identical prefill and bundle output; on the runner they took about 33 of the 73 build minutes. Check the next release run's Build time.
