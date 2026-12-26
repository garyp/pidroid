---
id: pid-1xts
status: open
deps: []
links: []
created: 2026-12-25T01:13:12Z
type: task
priority: 2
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

**2026-12-25T11:08:44Z**

Finish this before the 2.2.0 release build (before the 2.2.0 version PR merges). Owner, 2026-12-25: reacted with a thumbs-up to the question whether to run this trial once billing is fixed. The temporary workflow is written and reviewed but not pushed: draft-trial/draft-trial.yml and README.md in the project's shared files. It runs from a throwaway branch (claude/draft-release-trial) under a trial-not-a-release-<run id> tag, never publishes and deletes only its own drafts. Wait until Actions runs again. Cloud sessions cannot delete branches, so the owner removes the branch afterwards. Check release.yml on main is unchanged since a8e8822c before running.

**2026-12-26T08:50:54Z**

2026-12-26: trial skipped before 2.2.0: the real draft build runs the same step, a failure costs one manual rerun, and the trial would leave a branch the owner must delete. Stays open, priority 2; it no longer gates 2.2.0.

**2026-12-26T14:49:46Z**

Moved out of the released 2.2.0 epic (pid-40lr) on 2026-12-26, unfinished; it has no parent until it is prioritised.

**2026-12-26T14:49:46Z**

The draft step ran successfully on GitHub Actions in the 2.2.0 build (Release run 51928608962), so creating a draft works. Only the replace and failed-upload paths are untried.

**2026-12-26T16:23:13Z**

2026-12-26 (tooling lane, after pid-1z0z): not run. Claude Code's auto mode refused the command that would push the temporary workflow, as destructive. The 2.2.0 draft build has since run the step's create path on a runner; replace and failed-upload cleanup are still untried. Stays open.
