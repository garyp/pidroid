---
id: pid-oqjh
status: open
deps: []
links: []
created: 2026-12-31T03:11:02Z
type: bug
priority: 3
tags: [runtime-js]
---
# A fetch answer with a few MB of lines under the 8 MB cap ends in CpuBudgetExceeded

git/iso.ts refuses more than 8 MB of lines before a pack and hands what is under that to isomorphic-git, whose parseUploadPackResponse reads every line again without pausing. Measured in review with shallow lines added to the test server's answer: at the default 2 s CPU slice a clone passes with 2 MB (38k lines) and fails with 4 MB (77k); at a 500 ms slice it passes with 0.5 MB and fails with 1 MB (19k). Real servers rarely send that many lines. Not new: 2.5.0 parses the same way. Source: review of pid-wous, 2026-12-31.

## Acceptance Criteria

An answer under the cap is read within the CPU slice, or the cap is one the parse can meet, with the number's measurement.
