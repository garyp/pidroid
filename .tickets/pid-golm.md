---
id: pid-golm
status: open
deps: []
links: []
created: 2026-12-28T12:59:01Z
type: bug
priority: 3
tags: [flaky, tests, core]
---
# Flaky: ui_runs::answer_after_agent_close_resumes_run can time out waiting for the agent to suspend

Failed once with 'suspended did not finish within 120 s' (core/pidroid-core/tests/common/mod.rs within, called from core/pidroid-core/tests/ui_runs.rs) in a cargo nextest run of the ui_runs tests with test-hooks, in a cloud session. It passed alone in 9 s and in a second run of the same 51 tests. Seen 2026-12-28 on the pid-oto7 branch, whose change does not touch suspension.

