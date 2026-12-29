# See what a version of PiDroid's own code changes, and offer it upstream

2026-12-29. Design only, for 2.6.0 (pid-9r3c, pid-ye08). Based on main db743435 and `docs/architecture.md`; the
product requirements are numbered in those two tickets ("9r3c-4", "ye08-3"). I read code and ran nothing.

Status: for the software architect's check.

## 1. What exists

- A version is `<data>/js/overlay/<id>/`, with `GenMeta` (`jsbuild/generations.rs`): the shipped commit it is on
  (`base_commit`), its tip (`commit`) and the assistant's description. Its changes are the single-parent chain
  `base_commit..commit` in Rust's own repository (`<data>/js/git`). Nothing prunes that store (`jsbuild/repo.rs`
  module comment) and backups carry it, so those commits can be read offline, on any later app version.
- An app update cherry-picks the chain onto the new shipped commit (`jsbuild/reconcile.rs`, `replay`), drops empty
  picks, keeps author and message, and installs the result **without asking**. Nothing records which new commit came
  from which approved one. The old version is set aside as "carried into N".
- The approval card's diff is against the running code and is deleted with the proposal row.
- Settings lists versions only (`ui/lib/settings/source_page.dart`; `UiJsGeneration` carries no commit ids).
- The `git` built-in pushes; the `github` built-in opens and finds pull requests. Neither forks. Both use the
  `github-token` secret, which the extension declares with its origins and Rust's egress swaps in.
- A **user job** (`broker/job.rs`) runs code under a lease that allows exactly the listed method and address pairs
  and one folder, raises no card, ignores allow grants and honours the user's denies.

## 2. Commitments that apply

Core holds no extension-specific code and names no extension (OD-35). Rust is the only boundary; the `github`
extension is as untrusted as any (OD-13). The user's informed choice is trusted (OD-36). Self-modification needs no
network or account (OD-34). Lists first, detail on a tap (OD-37). Release updates keep data. Don't over-engineer
(OD-8). Upstream first: isomorphic-git (push), GitHub REST (forks, pulls). The Web Share Target API is the nearest web
standard (OD-39) but is a service-worker and web-manifest protocol for receiving shares; it does not fit.

## 3. Provenance of each change

`GenMeta` gains one optional field:

```rust
#[serde(default)]
changes: Vec<Change>,   // oldest first
struct Change { commit: Option<String>, approved: String }   // commit None: dropped by an update
```

`approved` is the commit the user last said yes to for this change. `commit` is what the version holds now.

- **Install from a card:** each commit of the chain gets `approved = commit`, unless the previous version already
  records that commit id, whose `approved` it keeps.
- **Carried by an update:** each picked commit keeps the `approved` of the commit it came from (or that commit's id
  when there is no record). An empty pick is kept as `commit: None`.

Both diffs are then recomputed from the store: `approved^..approved` and `commit^..commit`.

**Stored format:** one added field in `meta.json`; old files read as empty. No rewrite at the update. The 2.5.0 to
2.6.0 update replays with 2.6.0 code, so the owner's running change is recorded by that very update, with the 2.5.0
commit as `approved`. A version that an earlier update had already carried shows its current diffs, and "as it was
before the last update" means the oldest commit we have a record of; the screen says nothing about moves it has no
record of.

**"Unchanged in the move"** (9r3c-4): the two commits change the same files with the same kinds of change, and each
file has the same removed and added lines in the same order (binary files: the same resulting blob). Line numbers
and surrounding context are ignored, whitespace is not. The row says **"Same lines added and removed"**, because the
code around them may differ; otherwise **"Changed in the update"**. Computed when the screen is read, not stored.
`git patch-id` is stricter (it includes context) and would call most moves changed.

## 4. The details screen (pid-9r3c)

Settings → PiDroid's own code → a version. (A tap on a row opens this screen; "Use this version" and "Try again"
move onto it.)

- Header: the release it is built on, its state (running, waiting, replaced, set aside with the reason).
- Changes, newest first: first line of the message (marked as the assistant's words), date, file count, lines added
  and removed, and the update state. Dropped changes are listed as "Already part of PiDroid". A change opens the
  full message and its files; a file opens its diff. A changed one has a two-way switch, "As you approved it" / "Now"
  (side by side does not fit a phone).
- "All changes compared with (release)": the files of `base_commit..commit`, each opening to its diff.
- Every file of a commit is listed, not only `runtime-js/src`; others are labelled "Not run by PiDroid". They are
  part of what a pull request would send.
- A set-aside version shows its reason; if a waiting review replaces it, a button opens that review. There is no
  other review to open for a set-aside version (to confirm with the product manager).

Everything is read from `<data>/js` only. Code: a new Rust module `jsbuild/history.rs` (list, per-file diff,
comparison), UI API in `ui/api`, one Flutter screen.

**Diff view.** The "Fix cut-off lines" thread owns it. Assumed: the widget takes `List<UiDiffLine>` for one file
(`DiffText` today, gaining wrapping and word highlighting), and Rust produces the lines with the same function as the
cards (`ext/proposal.rs` `diff_detail`), called one file at a time, so its caps apply per file and are stated. When
diffs of any length arrive (pieces fetched by id), this screen's per-file call takes the same range argument.

## 5. Create pull request (pid-ye08)

### 5.1 How the core offers it without knowing the extension

| Option | Gives | Costs |
|---|---|---|
| A. A button that drafts a message to the assistant | No new surface | Needs a model and the network before anything is shown; cards afterwards, so the tap is not the approval (ye08-2, 3 fail) |
| B. The `github` extension's own settings page (pid-h045) | No new extension point | The extension has no way to read the versions' commits, and the button is not on the change (ye08-1 fails) |
| **C. A "publish" contribution any extension can declare** | Button on the change, one app-drawn form, one tap | One new extension point |

**C is recommended.** It is to "send these commits somewhere" what `registerProvider` is to models: the core knows the
shape, not who fills it. It reuses user jobs and the no-conversation handler call that pid-h045 builds.

```json
"pidroid": { "publish": { "label": "Create pull request", "origins": ["https://github.com", "https://api.github.com"] } }
```

```ts
definePiDroidExtension({
  publish: {
    plan(input: PublishInput): PublishPlan,                 // pure, offline: no network is reachable
    send(input: PublishInput, page: SettingsContext): Promise<PublishResult>,
    status?(url: string, page: SettingsContext): Promise<{ state: string }>,
  },
});
// PublishInput:  { upstream: string, target: string, branch: string, title: string, body: string,
//                  base: string, head: string, repo: string /* folder */ }
// PublishPlan:   { requests: { method: string, url: string }[] } | { error: string }
// PublishResult: { url: string } | { error: string, target?: string }  // target: a suggested other destination
```

The core lists installed publishers from their manifests (offline, no code run). One publisher: the button is its
`label`. Several: a chooser naming each extension. None: only the patch file.

### 5.2 The form, and what the tap authorises

The app draws it: destination repository (prefilled with the source's upstream, `jsbuild/repo.rs` `ORIGIN`, never
the agent-writable git config), branch (`pidroid/<words-of-title>-<6 hex>`), title, description (from the version's
description and commit messages), the commits (all of them: each one is sent, including anything a later commit
removes again), and the diff one tap away. Below, in the app's voice:

> (GitHub extension, shipped with PiDroid) sends this to **github.com** and **api.github.com** with your saved GitHub
> sign-in. While it runs it can change anything in **owner/name** as you. A public repository can be read by anyone.

with the exact addresses folded under "Addresses".

`plan` returns those addresses as the form is edited. Rust refuses a plan with an address outside the manifest's
`origins` or on a private network. The tap starts a user job over exactly those method and address pairs plus one new
job folder; then `send` runs under it. No card. No grant is stored; the lease ends with the job. A saved deny still
refuses. This is the same account a permission card gives (an extension declares its requests up front), shown on a
form instead.

The second sentence of the notice is needed because Rust cannot tell refs apart inside `git-receive-pack`: the same
address that pushes a new branch can delete one. The extension is untrusted, so Rust's guarantee is where it can
send and whose sign-in it uses, not what bytes it sends.

### 5.3 What Rust hands the extension

In the job folder Rust writes a small bare repository from its own store: the version's commits with their trees and
blobs, the base commit and its tree, `shallow` naming the base, and `refs/heads/<branch>` at the tip. It is built
from the same ids the form showed. The extension cannot read Rust's store, and the agent's working copy may not have
the commits. No lease but this job's reaches the folder; it is deleted when the job ends.

### 5.4 The `github` extension's side

- `send` pushes `refs/heads/<branch>` with isomorphic-git `push` (no force), then `POST /repos/{target}/pulls`
  with `base: "main"` (or the repository's default branch), and returns the pull request's `html_url`.
- **The commits are sent as they are**, on top of the release's commit, which is on upstream `main` for a release
  build. GitHub compares from the merge base, so no rebase is needed and what the user saw is what arrives. Conflicts
  with a newer `main` show on the pull request.
- **Base commit not upstream** (a development build): `GET /repos/{target}/commits/{base}` fails; the message is
  "This build's source is not on GitHub. Share it as a patch file instead."
- **No push rights:** `GET /repos/{target}` says so before anything is pushed. The result suggests
  `target: "<login>/<name>"` (from `GET /user`); the form shows it with "You can't write to owner/name. Send from your
  own copy (a fork) instead", and a second tap, with its own addresses, creates the fork
  (`POST /repos/{owner}/{name}/forks`, asynchronous, polled), pushes there and opens the pull request with
  `head: "<login>:<branch>"`.
- **Token kind:** a fine-grained token cannot contribute to a public repository its user is not a member of; that
  needs a classic token with `public_repo`. The error says so. (From GitHub's published limitation list as reported
  by search results; `docs.github.com` is blocked here, so confirm before the copy is written.) The owner pushes to
  their own repository and is not affected.
- **Branch exists or a pull request is open:** nothing is forced. The result links the open one; a new branch name
  sends a new one.
- **Shallow push:** whether isomorphic-git sends only the new objects from such a repository, or the whole base tree
  too (a few MB, still accepted), is not verified. The first task of the build is that spike.
- It does not import the `git` extension; it uses isomorphic-git itself. `fs` for a job folder is the ordinary one.
- Asking the assistant for a pull request works as today.

### 5.5 Author

Commits keep "PiDroid agent <agent@pidroid.invalid>" unless the assistant set another. GitHub shows the pull request
as the user's. Changing authors would change the ids the user reviewed.

### 5.6 After, offline, and no account

- Rust stores the returned link per version (`publications.json` in the version's folder: publisher, URL, time),
  checked to be `https` on a declared origin. A failure is shown on the screen with the reason and Retry, and stays
  until the next try.
- State: opening the screen online calls `status` under a job holding the one `GET` it plans for that link. Offline
  or on failure the link shows without a state.
- No sign-in saved: the form says the publisher needs it and opens the existing secret card (the app knows the
  declared secret from the manifest). Nothing is planned or sent.
- Offline: the form opens; sending fails with "No connection" and Retry.
- **Share as a patch file** (core, no extension, no account): Rust writes a `git format-patch` style mbox of the
  version's commits and the app shares it through the existing `FileProvider` share. It is plain git, so no host
  code. A version with a binary change says it cannot be shared this way. Check for a maintained Rust crate before
  writing the formatter; `gix` has none as far as I saw.

The pull request and patch cover the whole version. Sending one change out of several would need a cherry-pick onto
the base and could conflict; left out unless the product manager wants it.

## 6. New surface

- Manifest key `pidroid.publish` (`label`, `origins`).
- Extension object key `publish` (`plan`, `send`, `status?`) and the types `PublishInput`, `PublishPlan`,
  `PublishResult`; the input's `repo` folder.
- Host calls into the runtime for the three handlers (beside pid-h045's `runSettings`), with a lease name
  `publish:<extension>` and a user-job scope.
- Stored data: `GenMeta.changes`; `publications.json` per version.
- UI API: version detail, per-file diff, publisher list, publish form and send, publish status, patch export.
- No new permission, verb, grant kind, `pidroid:*` export or host function.

Nearest existing mechanisms not reused: the approval card (answers a tool call in a conversation; ye08 asks for one
tap on a form); slots and settings pages (pid-h045: the extension draws them, and it has no commits to draw); the
`git` tool (calling one extension from the core or from another is what OD-35 rules out); `registerProvider` (same
pattern, wrong shape). pid-oe8z's `askAddress` form is the closest: it also collects typed input in the app and starts
a user job. It differs in who starts (a core screen, not the extension's page) and in the addresses (planned from the
input, not "everything under the typed one"). The two should share the job-running code.

## 7. Build order

1. `GenMeta.changes`, written at install and carry. Small; must be in 2.6.0, or the next update records nothing.
2. `history.rs`, the details screen and diffs (closes pid-9r3c). After the diff-view fix.
3. Share as a patch file.
4. The publish contribution, the form and the `github` implementation (closes pid-ye08). After pid-h045's step 1
   (running a handler with no conversation). Emulator with the mock GitHub server, then one real check.

## 8. For the owner

1. **One tap gives the extension write access to the whole destination repository while it sends** (5.2). Recommend
   accepting it, with the sentence on the form: narrowing it to one branch needs Rust to read git's push protocol.
2. **Commits keep "PiDroid agent" as author** (5.5). Recommend keeping it, so what is sent is exactly what was
   reviewed.

## 9. Not verified

The shallow push (5.4); fork creation and token limits against GitHub; that a job folder can be given to
isomorphic-git's `fs` as it stands; that no store-pruning path exists beyond what `repo.rs` states.
