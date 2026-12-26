---
id: pid-iqld
status: in_progress
deps: []
links: []
created: 2026-12-26T14:40:49Z
type: chore
priority: 1
tags: [tooling, tests]
---
# Put the local PR checks script in the repo

Running the PR checks locally, for the changed files only, is the pre-merge gate (AGENTS.md, 'Testing cadence'), but the script that does it (ci-local/run.sh with its README) lives only in the project's shared files. It copies ci.yml's path filters and job commands by hand (from main at 0acdd16b), so it can drift unnoticed, and a thread has to know it exists. Move it to scripts/ (say scripts/ci-local.sh), name it in AGENTS.md's testing section and docs/agent-memory, and make drift from .github/workflows/ci.yml fail a check, or have CI and the script call the same commands. It must run the rustfmt job through scripts/test.sh --only format, which also checks the modules cargo fmt skips (a format failure in one was found late on PR 222). Noted in the 2.1.0 retrospective and confirmed in the 2.2.0 one.

## Acceptance Criteria

One command in the repo runs exactly the PR checks the branch's changed files need, and a change to ci.yml's filters or jobs that the script lacks is caught.

