---
id: pid-30cq
status: closed
deps: []
links: []
created: 2026-12-31T09:47:14Z
type: bug
priority: 2
tags: [tests, release-2-6]
---
# Two lib unit tests fail in test.sh's no-hooks pass

ext::store a_placed_version_records_whether_it_is_bundled (#466) and summary::an_optional_dependency_with_no_entry_is_said_to_be_left_out (#493) need the derived build facts, which only a test-hooks build has without a boot, so 'cargo nextest run -p pidroid-core --lib' fails them (seen in the 2.6.0 release suite on bf390d55; 889 of 891 passed, and both run in the workspace pass). PR CI's quick tier never runs that pass. Gate them on test-hooks. Merge after 2.6.0 is built, so the release round is not rerun for a test-only change.

