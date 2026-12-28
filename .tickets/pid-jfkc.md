---
id: pid-jfkc
status: in_progress
deps: []
links: []
created: 2026-12-27T19:50:56Z
type: bug
priority: 3
tags: [release-2-5, ui]
---
# The composer can keep a sent message while its turn hangs

Seen twice in the 2.4.0 update check: during a hung turn the composer still held the whole sent message, with Stop and Send both shown, and kept it after Stop. A rerun on a small repository cleared it. ui/lib/composer.dart has no change since 2.3.0 apart from a dependency commit. Not explained.

