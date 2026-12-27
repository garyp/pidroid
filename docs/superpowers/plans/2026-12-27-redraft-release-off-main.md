# Redraft a release while main moves on (pid-e5z7)

**Goal:** a fix to an unpublished release is built and drafted without the next release's work, and `main` stays open.

**Design:** a manual "Release" run on `main` takes an optional `commit`, a full SHA to build instead of `main`'s. The
run's ref stays `main`, so it works whether or not the `release` environment is limited to `main`, and the steps that
see the signing key come from `main`. Alternatives considered:

- *Dispatch from the fix's branch:* no input needed, but the environment must admit every work branch, and the branch's
  own workflow file would get the key and do its own checking.
- *Release branches with a ruleset:* owner setup, and a cloud session can push only its own branch.

**Checks before the build** (`scripts/release-decide.sh`, from `main`'s checkout): `commit` is a full SHA; it is on a
branch of this repository (GitHub serves fork and pull request commits from the same object store, so existing is not
enough); it descends from the version's draft, or without a draft from the commit that set `versionName` on `main`; the
version is unreleased and has a changelog entry in that commit; its `.github/workflows` equals `main`'s.

The last one is a GitHub limit: creating a release may need the Workflows permission, which `GITHUB_TOKEN` cannot have
([permissions](https://docs.github.com/en/rest/authentication/permissions-required-for-fine-grained-personal-access-tokens)).
Projects report a 403, drafts included, when the target's workflow files differ from the default branch's
([example](https://github.com/sisyphuslabs/doriterm/issues/4650)).

**Tasks:** 1. `scripts/release-decide-test.sh`, failing, then the script (moved out of `release.yml`). 2. `release.yml`:
the input, and the chosen commit in the checkout and the draft's target. 3. `docs/release/checklist.md`.

**Verification:** the test, actionlint, `scripts/pr-checks.sh`. The workflow itself is first run at the next release.
