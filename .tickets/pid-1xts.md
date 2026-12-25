---
id: pid-1xts
status: open
deps: []
links: []
created: 2026-12-25T01:13:12Z
type: task
priority: 1
external-ref: gh-200
tags: [tooling]
---
# Try the Release draft step on GitHub Actions with a dummy file

The 'Draft GitHub Release' step of .github/workflows/release.yml (pid-puys) has not run on GitHub Actions, which cannot run while GitHub billing is broken (2026-12-25). Once Actions runs again, try the step's gh commands from a temporary branch with a push trigger (docs/agent-memory/github-actions.md) and a dummy file under a tag name no real release uses: create a draft, replace it (delete the older draft, create again), and delete it. Also check that a failed upload leaves no draft.

## Acceptance Criteria

Create, replace and delete of a draft release worked on a runner; no dummy draft, tag or temporary branch is left.


## Notes

**2026-12-25T01:30:46Z**

Needs the owner's agreement first: the trial creates a draft release on the real repository. Also tidy while there: in release.yml's cleanup, empty 'partial' when the release listing fails; emulator-release.sh --save should not fail on a tag fetch error.
