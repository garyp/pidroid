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

- [ ] **Dependencies (W8).** Bump `webpki-roots` (`core/Cargo.toml`) and the bundled packages (`runtime-js`: pi-ai,
  Pi Durable, pi-mcp, A2UI) to their latest versions within the exact-pin policy. Record the versions for the release
  notes. Read the dependencies' release notes and ticket what is worth adopting or lets PiDroid code go (`AGENTS.md`,
  "Dependencies"); QuickJS comes through `rquickjs`.
- [ ] **Tests (release-blocking).** In two cloud sessions at once, on the commit to release; record its SHA.
  - Suite: `PIDROID_REQUIRE_AUDIT=1 mise exec -- scripts/test.sh`, with the Android section.
  - Journeys and self-tests: `mise exec -- scripts/emulator-selftest.sh all` and
    `mise exec -- scripts/emulator-selftest.sh ui`.
- [ ] **Data compatibility (release-blocking from the second release).** Data written by the last release opens:
  its data-dir fixture (`core/pidroid-core/tests/fixtures/datadir-<version>/`) passes, and every format changed since
  has a migration (`AGENTS.md`, "Data compatibility").
- [ ] **Changelog (release-blocking).** The agent summarizes everything since the last `v*` tag (`git fetch --tags
  origin`, then `git log --cherry-pick --right-only <tag>...origin/main`, which leaves out fixes the last release
  already has from its own branch, and the merged PRs) as `## <version>` in `docs/CHANGELOG.md`, in the version PR,
  where the owner reviews it:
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
- [ ] **No older draft.** Before bumping, check for unpublished drafts
  (`gh api repos/garyp/pidroid/releases --jq '.[] | select(.draft) | "\(.id) \(.tag_name)"'`) and ask the owner to
  publish or delete each one on the repository's Releases page: a cloud session cannot write releases. A draft of an older version published after a newer release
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
  committed `RELEASE_CERT_SHA256` (`scripts/release-check.sh`, also in `README.md`);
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

## 3. Publish (while the draft builds)

Only the owner can publish: a cloud session is refused ("releases is not permitted for this session type"). Ask for
both of the owner's steps in one message, as soon as the draft is saved:

1. Try the signed draft on the phone: export a backup, install the APK over the last release, and send a message.
   For 2.3.0 only, also ask it to clone https://github.com/garyp/pidroid into a new folder, show the last commit and
   commit a small change: the emulator checks of the shallow clone use a mock GitHub.
2. Tap "Publish release" once the agent says the released commit's tests have passed.

A new draft replaces the tried one, so it needs a new phone trial.

The released commit is the one the "Release" run built: the version PR's merge commit
(`gh api repos/garyp/pidroid/pulls/<pr> --jq .merge_commit_sha`), or, after a manual run with `publish`, that run's
commit, or its `commit` input when it had one (GitHub shows such a run with `main`'s commit). The draft's
`target_commitish` names it in every case. Check it out for the tests below
(`git fetch origin && git checkout <released>`).

- [ ] **Tests on the released commit (release-blocking).** The suite, journeys and self-tests of section 1 need no
  rerun if they passed on a commit that differs only in `versionName`, `docs/CHANGELOG.md` and
  `docs/release/known-limits.md`: `git diff --stat <tested> <released>` lists no file but those two documents and
  `ui/android/app/build.gradle.kts`, and `git diff <tested> <released> -- ui/android/app/build.gradle.kts` changes only
  the `versionName` line. Skipping also needs the version PR's CI to have passed, including "Flutter format, analyze
  and test", whose UI tests render both documents; then run `scripts/changelog-section-test.sh`. Run the audits
  either way:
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
  `pidroid-<version>-symbols.zip`, both `uploaded`; otherwise build a new draft. Then publish, which creates the tag
  `v<version>` (Obtainium then sees the release): when every check above has passed and the owner's phone trial is good,
  tell the owner to tap "Publish release" on the draft.

## 4. After the release

- [ ] **Keep the APKs for the next upgrade test:** `mise exec -- scripts/emulator-release.sh --save <version>`. A
  missing set is built from the tag by the next test, which takes a full build longer.
- [ ] **Data-dir fixture (every release).** With the released commit checked out, run
  `mise exec -- bash scripts/capture-datadir-fixture.sh <version>`: it writes
  `core/pidroid-core/tests/fixtures/datadir-<version>/` and never overwrites an older one. In a PR against `main`,
  commit that directory, add it to `FIXTURES` in `core/pidroid-core/tests/backup.rs`, and add tests there that open
  it, restore its export and pin its format versions. The next release's data compatibility check runs them.
- [ ] **On the Pixel:** install the APK from the release (an update over the last release keeps its data). Run
  `ui/android/README.md` item 40 (owner, 2026-12-21: after the release, not blocking it). Items 38, 39 and 39a are
  not run for each release (product manager, 2026-12-28, to keep the owner's phone checks few): pid-cijl holds
  item 38, and items 39 and 39a move to emulator checks (pid-rwgz, pid-g15b). Never
  install a throwaway-signed `app.pidroid` on a phone (G15).

## Before a wider release

PiDroid has no security policy or vulnerability channel yet (owner, 2026-12-21). Before other people use it, add
them: a `SECURITY.md` or GitHub private vulnerability reporting, and a target time for fixed releases.
