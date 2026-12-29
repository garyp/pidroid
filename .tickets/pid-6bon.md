---
id: pid-6bon
status: open
deps: []
links: [pid-i361]
created: 2026-12-28T22:39:16Z
type: bug
priority: 3
tags: [core]
---
# Turn off an installed extension whose device source a later PiDroid removed, rather than refusing it as corrupt

An installed extension may declare "<verb> /device/<source>" in pidroid.declares (core/pidroid-core/src/ext/manifest.rs is_declared_kind). If a later release removes the source, or its last op with that verb, check_row (ext/store.rs) no longer parses the stored manifest and to_version reports PolicyError::Corrupt, which fails the whole query it is part of (ExtensionStore::query collects every row). The extension should instead be turned off with a notice, as other extensions a release can no longer load are. No release has removed a source. Source: review of pid-fics.

## Acceptance Criteria

A stored version naming a missing device source or verb is left off with a notice; the other extensions still list and load; a test covers it


## Notes

**2026-12-28T23:24:06Z**

Must be done before any release that removes a device source or drops a source's last op of a verb.
