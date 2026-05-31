/**
 * NOTE: This test file covered the legacy onCustomEntryAction checklist
 * reload/reconstruction journey (session_start, getBranch, multiple
 * .msg-checklist entries, disabled checkboxes).
 * The sample-checklist extension was ported to the A2UI surface-driven pattern
 * in Task 8. Reload and reconstruction are now handled by reconstructItems()
 * from session history, tested via:
 *   - tests/e2e/a2ui-checklist.spec.ts (live surface toggle round-trip)
 *   - tests/checklist-widget.test.ts (unit coverage for ChecklistWidget)
 *   - tests/reconstruct.test.ts (unit coverage for reconstructItems)
 *
 * This file is intentionally empty to avoid stale test failures.
 */
