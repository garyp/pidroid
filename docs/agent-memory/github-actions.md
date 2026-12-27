---
name: GitHub Actions from cloud sessions
description: Read runs and job logs with gh api; workflow_dispatch needs main; test a workflow with a temporary branch push trigger
last-checked: 2026-12-27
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
- The 2-vCPU runner is slow for the Rust tests: the test binaries compile in about 12 min cold, and pidroid-core's
  integration tests need about 70 min of runner time (2026-12-23: median 2.2 s, p90 12 s, a few over 60 s), hence the
  quick tier in ci.yml and the four-way split in full.yml (each part about 35-47 min). A job that hits `timeout-minutes` is cancelled and rust-cache saves nothing; a step that hits its
  own limit fails, and with `cache-on-failure` the cache is still saved.
- nexte.st (nextest's docs) is not reachable from a session; `cargo nextest <command> --help` and a small local try
  (`cargo nextest archive -p <small crate>`) answer most questions.
- The runner's Android SDK (`$ANDROID_HOME`) has `sdkmanager` under `cmdline-tools/latest/bin`, not on `PATH`
  (2026-12-22).
- The runner's git is newer than a session's (2.56 against 2.43, 2026-12-26) and runs maintenance in the background,
  which broke tests that compare `.git` and passed locally. A test that runs `git` sets `maintenance.auto=false`.
- A workflow's `GITHUB_TOKEN` cannot create a release, even a draft, whose target commit adds or changes a file under
  `.github/workflows/` relative to `main`: that takes the Workflows permission, and the call gets a 404 or 403 (GitHub's
  REST docs, "Create a release"). `scripts/release-decide.sh` refuses such a commit before the build.
