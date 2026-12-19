---
id: pid-6s3k
status: open
deps: [pid-3q46]
links: []
created: 2026-12-19T00:00:00Z
type: chore
priority: 3
tags: [phase-8, review, tests]
---
# Phase 8 test gaps

- core/pidroid-core/tests/ui_slots.rs:437 slot_set_host_fn_stores_entry lacks order and conversationId checks.
- The catalog test (ui_slots.rs, near :650) greps source instead of exercising behaviour.
- No test that /app is overwritten (Rust refuses /app on write; test the boundary).
- Status JSON is duplicated in a Flutter test (ui/test/ui_slots_test.dart / run_row_test.dart): share a fixture.
Add one integration test per lifecycle edge that crosses tasks (final-review Recommendations): a run blocked on a card with the agent idle, Stop with only a run live.
Source: Phase 8 final review, 2026-12-19 (deferred minors triage, epic pid-3q46). (T3, T5, T6 minors)

