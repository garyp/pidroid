# PiDroid release checklist

The steps for each PiDroid release, in order. Items marked **release-blocking** stop the release until they pass. PiDroid
is single-user (the owner) for now; the steps assume that (owner, 2026-12-21). Keep this current when a step changes.

## The release key (once)

Made on the owner's machine and kept only there (with an offline backup: a lost key means no later APK can update an
installed one) and in the GitHub environment `release`:

```sh
keytool -genkeypair -v -storetype PKCS12 -keystore pidroid-release.jks -alias pidroid -keyalg RSA -keysize 4096 -validity 10000 -dname "CN=PiDroid"
base64 -w0 pidroid-release.jks   # the value of PIDROID_KEYSTORE_BASE64
```

The environment's secrets: `PIDROID_KEYSTORE_BASE64`, `PIDROID_KEYSTORE_PASSWORD` and `PIDROID_KEY_PASSWORD` (the
same password for PKCS12). Its variable `PIDROID_KEY_ALIAS` names the alias (default `pidroid`).

## 1. Before the version bump

- [ ] **Release ticket (release-blocking).** When the version has a ticket titled `Release <version>`, every ticket
  it depends on is closed (`scripts/tk dep tree <id>`). Those are what the release cannot ship without.
- [ ] **Dependencies (W8).** Bump `webpki-roots` (`core/Cargo.toml`) and the bundled packages (`runtime-js`: pi-ai,
  Pi Durable, pi-mcp, A2UI) to their latest versions within the exact-pin policy. Record the versions for the release
  notes. Read the dependencies' release notes and ticket what is worth adopting or lets PiDroid code go (`AGENTS.md`,
  "Dependencies"); QuickJS comes through `rquickjs`.
- [ ] **Tests (release-blocking).** On the commit to release; record its SHA. Start this round only once every change
  in the release's scope has merged. Work that a later change cannot spoil, such as drafting the version PR or seeding
  the last release's state on an emulator, can start earlier.

  The suite and the journeys run in two cloud sessions at once. A thread cannot open a second session itself: ask the
  coordinator for a second thread, and give it the SHA and its part.
  - Suite: `PIDROID_REQUIRE_AUDIT=1 mise exec -- scripts/test.sh`, with the Android section.
  - Journeys and self-tests: `mise exec -- scripts/emulator-selftest.sh all` and
    `mise exec -- scripts/emulator-selftest.sh ui`.

  Optional, not the default: a third session splits the core tests, which shortens the suite at the price of one more
  cold build. The suite's session adds `--partition 1/2`, and the third runs
  `mise exec -- scripts/test.sh --only runtime-js,workspace,remote --partition 2/2`.

  A failed journey does not stop the others. The `ui` run ends by printing a `rerun:` command for each shard that
  failed, which runs its failed journeys with the same APK: run it from the same checkout. A failure that passes on a
  rerun is still reported and ticketed (search first).
- [ ] **A later commit (a fix, a late merge, the version PR).** For each SHA that a part of the round passed on, run
  `scripts/release-retest.sh <that SHA> <the new commit>` and run only what it prints. Record the new SHA.
- [ ] **Data compatibility (release-blocking from the second release).** Data written by the last release opens:
  its data-dir fixture (`core/pidroid-core/tests/fixtures/datadir-<version>/`) passes, and every format changed since
  has a migration (`AGENTS.md`, "Data compatibility").
- [ ] **Changelog (release-blocking).** The agent summarizes everything since the last `v*` tag (`git fetch --tags
  origin`, then `git log --cherry-pick --right-only <tag>...origin/main`, which leaves out fixes the last release
  already has from its own branch, and the merged PRs) as `## <version>` in `docs/CHANGELOG.md`, in the version PR:
  - `### For you`: changes the user can see or notice.
  - `### For the agent`: changes PiDroid's own agent can see or use (tools, extension APIs, prompts) that are not
    already under "For you".
  - `### Internal`: everything else worth recording, with any bundled versions that changed since the last release
    (such as pi-ai, Pi Durable, webpki-roots); don't list unchanged ones.

  Omit an empty section. Summarize: no list of commits or PRs. End each entry with the tickets and PRs it comes
  from, as `(pid-ab12, #123)`: those that apply, one or both.

  In the same PR, the agent checks `docs/release/known-limits.md` against the same changes and updates it for limits
  added, changed or gone. It is a short list of the major unresolved issues and the things that would surprise the
  user (see "Known limits" in `AGENTS.md`), not the bug backlog: minor bugs go in tickets only.

  `scripts/changelog-section.sh <version>` prints the release notes' text. A `versionName` already on `main` but never
  released gets its entry the same way, followed by a manual "Release" run with `publish`.
- [ ] **The owner reviews the release notes (release-blocking).** As soon as the version PR is open with its
  changelog entry, send the owner the entry's text and any change to the known limits, in the message itself, and wait
  for their approval before merging the PR: the merge builds the APK, and What's new is inside it, so a later wording
  change needs a new build. Testing goes on meanwhile. Whenever the entry changes after their approval, show them the
  change and get approval again. In the same message, say whether this release needs a test on their phone (section 3).

  When the release adds public extension API (a `pidroid:*` export, a manifest key, a host function, a permission or
  grant kind: the "New surface" headings of its PRs), list each new one in that message too: what it does, in one line,
  and why it is needed and why nothing existing serves.
- [ ] **No older draft.** Before bumping, check for unpublished drafts
  (`gh api repos/garyp/pidroid/releases --jq '.[] | select(.draft) | "\(.id) \(.tag_name)"'`) and ask the owner to
  publish it (section 3) if it is tested and its notes are approved, or else delete it on the repository's Releases
  page: a cloud session cannot delete one. A draft of an older version published after a newer release
  could be offered by Obtainium as the latest, and the upgrade test does not count an unpublished version.
- [ ] **Version.** A PR sets `versionName` in `ui/android/app/build.gradle.kts` to the new version, with no GitHub
  Release yet. `versionCode` follows from it (major * 10000 + minor * 100 + patch), higher than every earlier release.

Not in the build (owner, 2026-12-21): Sign in with ChatGPT (`PIDROID_OPENAI_SIWC_CLIENT_ID` unset, so compiled out;
Decision 17) and `PIDROID_MCP_CIMD_URL` (D1). `scripts/release-check.sh` checks the first.

## 2. The build (GitHub Actions)

Merge the version PR into `main` (the GitHub app on a phone is enough). When a push to `main` changes `versionName`
to one with no `v<versionName>` tag, the "Release" workflow (`.github/workflows/release.yml`):

- builds the arm64-v8a release APK signed with the release key (the secrets of the GitHub environment `release`; the
  key never enters the repository or a cloud session);
- fails if the APK is unsigned;
- runs `scripts/release-check.sh` (R1, release-blocking): manifest, libraries, ABI and certificate, against the
  committed `RELEASE_CERT_SHA256` (`scripts/release-check.sh`, also in `README.md`). It also fails unless the source
  inside the APK is the released commit's clean tree (`PIDROID_RELEASE_COMMIT`): a build step that changes a tracked
  file, or adds one under `runtime-js/src`, before the JS and the core are built fails the run, which lists the
  changed files;
- saves a **draft** GitHub Release `v<versionName>` on the merged commit, with `pidroid-<version>.apk`, the unstripped
  native libraries (`pidroid-<version>-symbols.zip`, to symbolicate crash reports) and notes holding the version's
  `docs/CHANGELOG.md` entry, then the APK's and the certificate's SHA-256. A version with no entry fails the run
  before the build.

A manual run ("Run workflow", from any branch) builds and checks the same APK as a workflow artifact (kept 7 days),
with no release. With `publish` set, on `main`, it drafts the release of the current `versionName` if that is not
published: for a failed release run, or after a fix to the code of a draft. A new draft replaces the version's
older one, notes and all. Ask the owner to delete the draft of a version you give up.

### Fix a draft while `main` has the next release's work

`main` stays open while a draft waits. A `publish` run on `main` would put the next release's work in the draft, so
build the fix from a branch off the draft's commit:

1. Merge the fix into `main` first, in a normal PR, so that no later release lacks it. If the release notes change, the
   PR also edits the version's entry in `docs/CHANGELOG.md`. A fix to code that `main` no longer has goes only on the
   branch below.
2. Start a branch at the draft's commit (its `target_commitish`, from the command in section 3; with no draft, the
   version PR's merge commit). A second fix starts at the second draft's commit, which has the first. Any branch will
   do, such as the session's own:

   ```sh
   git fetch origin && git checkout -B <branch> <draft commit>
   git cherry-pick <the fix's commit on main>
   git diff --stat HEAD origin/main -- .github/workflows
   # Only if that listed files:
   git restore --source=origin/main --staged --worktree .github scripts/pr-checks.sh &&
     git commit -m "Take main's workflows"
   git push origin <branch>   # --force-with-lease when reusing a merged branch
   ```

   The workflow files must be `main`'s because GitHub refuses the workflow's token a release whose own differ. They
   are not in the APK. Leave `versionName` alone. The run's steps are `main`'s and use the commit's scripts and tool
   pins, so the build can fail if `main`'s toolchain expects things the older commit lacks: bring those to the branch.
3. Run `scripts/pr-checks.sh` on the branch, then run the workflow **on `main`** with `publish` and the branch's full
   commit SHA as `commit`:

   ```sh
   gh api -X POST repos/garyp/pidroid/actions/workflows/release.yml/dispatches \
     -f ref=main -F 'inputs[publish]=true' -f 'inputs[commit]=<full SHA>'
   ```

   It fails before the build (`scripts/release-decide.sh`) unless the commit is on a branch of this repository, descends
   from the draft's commit (or the version's, with no draft), has the version's changelog entry and has `main`'s
   workflow files.
4. Continue with section 3 on that commit. Don't merge the branch, and don't reset or delete it before the release is
   published: the tag then keeps its commits.

## 3. Publish

The agent publishes, with the "Publish release" workflow: a cloud session cannot write releases itself. The owner is
not asked for a smoke test (owner, 2026-12-28).

Ask the owner to try the draft only when this release has something specific that needs a real device and that no
emulator run can show: for example hardware-backed keys, how a phone maker's Android treats background work or
notifications, a sign-in or service that needs the owner's own account, or a new native library or a change to how the
arm64 APK is built (the tests run x86_64 only). Say what to do and what to look for, and ask them to export a backup
first. Then publish once they say it is good. A new draft replaces the tried one, so it needs a new trial.

The released commit is the one the "Release" run built: the version PR's merge commit
(`gh api repos/garyp/pidroid/pulls/<pr> --jq .merge_commit_sha`), or, after a manual run with `publish`, that run's
commit, or its `commit` input when it had one (GitHub shows such a run with `main`'s commit). The draft's
`target_commitish` names it in every case. Check it out for the tests below
(`git fetch origin && git checkout <released>`).

- [ ] **Tests on the released commit (release-blocking).** For each SHA that a part of section 1's round passed on, run
  `scripts/release-retest.sh <that SHA> <released>`, and run what it prints. `rerun: documents` means only
  `versionName`, `docs/CHANGELOG.md` or `docs/release/known-limits.md` changed in what a test reads: that also needs
  the version PR's CI to have passed, including "Flutter format, analyze and test". Run the audits whatever it prints:
  `PIDROID_REQUIRE_AUDIT=1 mise exec -- scripts/test.sh --only deny,npm-audit`.
- [ ] **Upgrade test (release-blocking).** On the released commit: `mise exec -- scripts/emulator-release.sh` (data
  survives the update from the last release; the release starts, updated and fresh). It passes only when a run ends
  with `UPGRADE TEST PASSED`: after a stop for a hand install, `--verify` checks the stopped step alone, so do the
  steps it lists as not run too, and record them.
  For 2.3.0 only: a "source folder is behind" Inbox item from the last release goes away once the folder is current.
- [ ] **Publish (release-blocking: the draft is whole and of the tested commit).** The "Release" run that built the
  released commit must have passed. A later run replaces the draft, so just before publishing check that no "Release"
  run is unfinished (this prints nothing):

  ```sh
  gh api repos/garyp/pidroid/actions/workflows/release.yml/runs \
    --jq '.workflow_runs[] | select(.status != "completed") | "\(.status) \(.html_url)"'
  ```

  Then read the draft's id, commit and files:

  ```sh
  gh api repos/garyp/pidroid/releases \
    --jq '.[] | select(.draft and .tag_name == "v<version>")
      | "\(.id) \(.target_commitish)", (.assets[] | "\(.name) \(.state)")'
  ```

  The commit must equal the full SHA of the commit the upgrade test ran on (`git rev-parse HEAD` there). If it
  differs, do not publish: test that commit, or build a new draft. The files must include `pidroid-<version>.apk` and
  `pidroid-<version>-symbols.zip`, both `uploaded`; otherwise build a new draft. When every check above has passed,
  the owner has approved the notes and any phone trial they were asked for is good, publish, which creates the tag
  `v<version>` (Obtainium then sees the release):

  ```sh
  gh api -X POST repos/garyp/pidroid/actions/workflows/publish-release.yml/dispatches \
    -f ref=main -f 'inputs[version]=<version>' -f 'inputs[commit]=<full SHA of the released commit>'
  ```

  Dispatch only when the command above shows no unfinished "Release" run: the two workflows share a concurrency
  group, where a newer waiting run cancels an older waiting one.

  The workflow (`scripts/release-publish.sh`) refuses unless there is one draft of the version, on that commit, with
  both files and that commit's changelog entry, and no newer release is published. Check that its run passed and the
  release is no longer a draft, then tell the owner it is out. GitHub may refuse the workflow's token the tag when
  `main`'s workflow files differ from the released commit's; then ask the owner to tap "Publish release" on the draft.

## 4. After the release

- [ ] **Record how long the checks took,** in the message that says the release is out: the start and end (UTC) of the
  suite, the self-tests, the journeys, the upgrade test and each rerun, with why it ran.
- [ ] **Keep the APKs for the next upgrade test:** `mise exec -- scripts/emulator-release.sh --save <version>`. A
  missing set is built from the tag by the next test, which takes a full build longer.
- [ ] **Data-dir fixture (every release).** With the released commit checked out, run
  `mise exec -- bash scripts/capture-datadir-fixture.sh <version>`: it writes
  `core/pidroid-core/tests/fixtures/datadir-<version>/` and never overwrites an older one. In a PR against `main`,
  commit that directory, add it to `FIXTURES` in `core/pidroid-core/tests/backup.rs`, and add tests there that open
  it, restore its export and pin its format versions. The next release's data compatibility check runs them.
- [ ] **On the Pixel (only when something specific needs it; owner, 2026-12-28):** `ui/android/README.md` item 40 and
  the like are not asked of the owner for every release. A check that must block the release is asked on the draft
  (section 3); one asked here does not block it.
  Items 38, 39 and 39a are not run for each release (product manager, 2026-12-28, to keep the owner's phone checks
  few): pid-cijl holds item 38, and items 39 and 39a move to emulator checks (pid-rwgz, pid-g15b). Never install a
  throwaway-signed `app.pidroid` on a phone (G15).

## Before a wider release

PiDroid has no security policy or vulnerability channel yet (owner, 2026-12-21). Before other people use it, add
them: a `SECURITY.md` or GitHub private vulnerability reporting, and a target time for fixed releases.
