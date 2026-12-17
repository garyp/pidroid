---
id: pid-lyji
status: closed
deps: []
links: []
created: 2026-12-16T07:58:44Z
type: task
priority: 2
parent: pid-qhj6
tags: [git-source, design, owner]
---
# Design: edit PiDroid's own JS through git

Write and settle the design for the git-source epic: docs/superpowers/specs/2026-12-16-pidroid-v2-git-source-editing-design.md. The owner reviews its decisions D1-D7 (whole monorepo shipped as a one-commit repository; repository at /files/repos/pidroid; gix in Rust, isomorphic-git in the agent; boot rebase in Rust; a clean rebase installs with no new approval; Rust never moves the user's branch; dirty builds ship a matching commit). Then write the plan; its tasks become children of pid-qhj6.

## Acceptance Criteria

The owner has reviewed D1-D7 and the plan is written with a ticket per task.


## Notes

**2026-12-16T08:39:55Z**

Owner reviewed and settled the design (D5: install a clean rebase without asking; D10: replay in the first start's setup step). Plan written: docs/superpowers/plans/2026-12-16-pidroid-v2-git-source-editing.md; task tickets pid-8sxy..pid-ki4v.
