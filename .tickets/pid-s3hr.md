---
id: pid-s3hr
status: open
deps: [pid-b0tj]
links: []
created: 2026-12-31T16:50:55Z
type: task
priority: 2
parent: pid-sov5
tags: [phase-10, security, release-2-7, owner-observations, runtime-js]
---
# Trusted process 3: permission decisions and answers in JavaScript

Task 9 of docs/superpowers/plans/2026-12-31-trusted-side-split.md. Requests, answers, saved permissions and the end of a call, written in TypeScript as one slice since they read each other's rows (design step 3), not yet used by the app. Its plan waits for the measurement of work with many file calls in pid-6bfk.

## Acceptance Criteria

Every committed exchange, and every exchange recorded while the whole Rust test suite runs, gives the same reply from the JavaScript.

