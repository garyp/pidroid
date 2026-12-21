---
name: GitHub Actions from cloud sessions
description: Read runs and job logs with gh api; workflow_dispatch needs main; test a workflow with a temporary branch push trigger
last-checked: 2026-12-21
---

- `gh api repos/garyp/pidroid/actions/runs?branch=<b>`, `.../runs/<id>/jobs` and `.../actions/jobs/<id>/logs` work,
  and `POST .../runs/<id>/cancel` cancels a run. Settings, environments and secrets paths are refused (403).
- A `workflow_dispatch` run needs the workflow on the default branch. To try a new workflow from a branch, add a
  temporary `push: branches: [<branch>]` trigger (one `push:` key: a duplicate key makes the file invalid and the run
  fails with no jobs, named by its path), then remove it before the PR. Every run costs the owner's minutes (private
  repo): cancel runs that will fail anyway.
- Artifact downloads (`.../artifacts/<id>/zip`) redirect to a blob host the proxy refuses. For an APK to feed
  `scripts/release-check-test.sh` (which reads only its manifest), link one with `aapt2 link --manifest` against a
  platform `android.jar`.
- Job-level `permissions:` replace the workflow's: list `contents: read` again, or checkout fails.
- The runner differs from a cloud session: `awk` orders `for (k in a)` differently (mawk in a session), checkouts are shallow, and
  `ANDROID_NDK_HOME` points at the runner's own NDK (`.github/actions/android-toolchain` resets it).
