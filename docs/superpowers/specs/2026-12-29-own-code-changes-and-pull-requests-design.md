# See what a version of PiDroid's own code changes, and offer it upstream

Design for pid-9r3c, pid-ye08 and pid-sfgm, checked against main ea6d0611 and `docs/architecture.md`. The product
requirements are numbered in the tickets ("9r3c-4", "ye08-3"). Claims about the code come from reading it. Sections 3, 4 and the patch file (5.6) are built; the pull request (section 5) is not.

Status of section 5: the software architect said yes with one change (the reserved folder, 5.4, made here) and the
product manager answered its questions. The architect answers again on each PR's "New surface" part. The architect's
earlier check of this document: `architecture/review-2.6.0/own-code-changes-and-pull-requests-architect-review.md` in
the project files.

## 1. What exists

- A version is `<data>/js/overlay/<id>/`, with `GenMeta` (`jsbuild/generations.rs`): the shipped commit it is on
  (`base_commit`), its tip (`commit`), the assistant's description and the record of its changes (section 3). Its
  changes are the single-parent chain `base_commit..commit` in Rust's own repository (`<data>/js/git`). Nothing prunes
  that store (`jsbuild/repo.rs`) and backups carry it, so those commits can be read offline, on any later app version.
- The store holds each shipped commit with its trees and blobs and no history.
- An app update cherry-picks the chain onto the new shipped commit (`jsbuild/reconcile.rs`, `replay`, using
  `git::cherry_pick`: a three-way merge of the commit's parent tree, the new base's tree and the commit's tree), drops
  empty picks, keeps author and message, and refuses a conflict or a merge commit.
- Settings has a screen per version (`ui/lib/settings/version_page.dart`, `jsbuild/history.rs`) with its changes, their
  diffs and "Share as a patch file" (`jsbuild/history/patch.rs`).
- The `git` built-in pushes; the `github` built-in opens and finds pull requests. Neither forks. Both declare the
  `github-token` secret with its origins, and Rust's egress swaps it in. The `git` built-in imports the
  `isomorphic-git` npm package and supplies its own `http` client.
- An installed extension can import npm packages listed in its `package.json` (`agent-docs/docs/extensions.md`, "npm
  packages").
- A **user job** (`broker/job.rs`) runs under a lease that allows exactly the listed method and address pairs (the
  query does not count) and one folder, raises no card, ignores allow grants and honours the user's denies. Core uses
  it for Add from git and for package downloads. No extension code runs under one yet.
- The assistant opens pull requests with the two tools, as `agent-docs/docs/own-code.md` says. It fetches and rebases
  onto upstream `main` only when the remote lacks the installed base, so a pull request from an older release can be
  made against the old source (pid-sfgm).

## 2. Commitments that apply

Core holds no extension-specific code and names no extension (OD-35): the core knows git, the source's URL and its
branch, and no forge. Rust is the only boundary, and the `github` extension is as untrusted as any (OD-13). The user's
informed choice is trusted (OD-36). Self-modification needs no network or account (OD-34): nothing here changes what is
installed or how, and only the pull request goes online. Lists first, detail on a tap (OD-37). Release updates keep
data. Don't over-engineer (OD-8). Limits come from the environment (OD-40). Upstream first: isomorphic-git (`fetch`,
`push`), GitHub REST (forks, pulls). No web or Node standard fits an extension's "publish these commits" handler
(OD-39; the Web Share Target API is a service-worker protocol for receiving shares).

## 3. Provenance of each change

`GenMeta` has an optional field:

```rust
#[serde(default)]
changes: Vec<Change>,   // oldest first
struct Change { commit: Option<String>, approved: String }   // commit None: dropped by an update
```

`approved` is the commit the user last said yes to for this change. `commit` is what the version holds now.

- **Install from a card:** each commit of the chain gets `approved = commit`, unless a kept version already records
  that commit id, whose `approved` it keeps. Every version's record is searched, newest first, not only the active
  one's: the version built on may be set aside, or the original code switched on. Dropped entries (`commit: None`) come
  from the newest version that records a commit of the chain (else from the active one) and keep their order among the
  other entries, also when a commit between them is amended, so the details screen still lists them.
- **Carried by an update:** each picked commit keeps the `approved` of the commit it came from (or that commit's id
  when there is no record). An empty pick is kept as `commit: None`. If the update creates no new version (nothing is
  left to run), the record stays only on the set-aside old one.

Both diffs are then recomputed from the store: `approved^..approved` and `commit^..commit`.

**Stored format:** a field in `meta.json` that reads as empty when absent, so older data needs no rewrite. A version
without a record shows its current diffs; "as you approved it" means the oldest commit there is a record of, and the
screen says nothing about moves it has no record of.

**"Unchanged in the move"** (9r3c-4): the two commits change the same files with the same kinds of change, and each
file has the same removed and added lines in the same order (binary files: the same resulting blob). Line numbers
and surrounding context are ignored, whitespace is not. The row says **"Carried over unchanged"**: the change itself is
the same, though the code around it may differ; otherwise **"Changed in the update"**. Computed when the screen is read, not stored.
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
- A set-aside version shows its reason in plain words, that PiDroid runs without it, and its action ("Try again"). An
  update that conflicts raises an Inbox notice, not a review, so the screen promises none.
- **After an update:** if any carried change reads "Changed in the update", the Inbox notice for the update is titled
  "Your code changes were carried over. 1 was changed", its body starts "Check that it still does what you approved.",
  and it opens the carried version's screen at them. With none changed it keeps the title "Your code changes were
  carried over". The count is worked out by `history.rs` when the Inbox item is built; the carried version is the one
  whose tip is the notice's `rebased` commit.

Everything is read from `<data>/js` only. Code: a new Rust module `jsbuild/history.rs` (list, per-file diff,
comparison), UI API in `ui/api`, one Flutter screen.

**Diff view.** Each file's diff is the review diff the approval cards use, for one file at a time, at any length.

## 5. Create pull request (pid-ye08, pid-sfgm)

A pull request holds only the user's change, on top of current upstream `main`, carried there by the same cherry-pick
as an app update. If it does not apply, the user is told and nothing is pushed.

### 5.1 How the core offers it without knowing the extension

| Option | Gives | Costs |
|---|---|---|
| A. A button that drafts a message to the assistant | No new surface | Needs a model and the network before anything is shown; cards afterwards, so the tap is not the approval (ye08-2, 3 fail) |
| B. The `github` extension's own settings page (pid-h045) | No new extension point | The extension has no way to read the versions' commits, and the button is not on the change (ye08-1 fails) |
| **C. A "publish" contribution any extension can declare** | Button on the change, one app-drawn form, one tap | One new extension point |

**C is recommended.** It is to "send these commits somewhere" what `registerProvider` is to models: the core knows the
shape, not who fills it. It reuses user jobs and pid-h045's call of a handler with no conversation: Rust's
`call_handler` (`agent/handler_call.rs`), which takes any lease and returns done, failed or cancelled, and the
runtime's `runHandler` and `cancelHandler` (`runs/handler-call.ts`). The handlers' `SettingsContext` comes from
`pidroid/settings.ts`. The job runner is this design's.

```json
"pidroid": { "publish": { "label": "Create pull request", "origins": ["https://github.com", "https://api.github.com"],
                        "secret": "github-token" } }
```

```ts
definePiDroidExtension({
  publish: {
    plan(input: PublishInput): PublishPlan,                        // no network, files or secret
    fetch(input: PublishInput, page: SettingsContext): Promise<void>,   // upstream's branch into input.repo
    send(input: PublishInput, page: SettingsContext): Promise<PublishResult>,
  },
});
// PublishInput:  { upstream: string /* URL */, ref: string /* "main" */, target: string /* as typed */,
//                  branch: string, title: string, body: string, repo: string /* a bare repository's folder */ }
// PublishPlan:   { requests: { method: string, url: string }[] } | { error: string }  // fetch's and send's
// PublishResult: { url: string } | { error: string, target?: string }  // target: a suggested other destination
```

The core knows no forge's naming rules: `upstream` is the source's URL (`jsbuild/repo.rs` `ORIGIN`, never the
agent-writable git config), `ref` is its branch, and `target` is the text in the form's destination field (prefilled
with `upstream`), which only the publisher reads. `plan` returns an error the form shows when the text names nothing it
can send to.

**`plan` runs under an empty lease** that Rust makes: no network, files or secret, and a time limit. A plan that
throws or runs out of time shows as "cannot be sent", with Retry.

The core lists installed publishers from their manifests (offline, no code run). The button is the publisher's
`label`, cleaned and cut like other extension texts, and always beside it, in the app's voice, the extension's name
and whether it shipped with PiDroid. Several publishers: a chooser of the same rows. None: only the patch file.

### 5.2 Who fetches, who rebases, and when

The publisher does the transport, both ways, and Rust does the rebase.

| Choice | Why, or why not |
|---|---|
| **The publisher fetches, Rust rebases** (chosen) | The publisher already speaks git. Rust has the user's commits, the cherry-pick an update uses and the diff the screen draws. Core gains no network code |
| Rust fetches | `gix` is built without a transport (`Cargo.toml` features), so core would gain a git network client |
| The publisher rebases | A second rebase process, in untrusted code, that the app would have to read back anyway to draw what changed |

**Upstream `main` is fetched after the tap.** Until the tap nothing leaves the phone at all (ye08-3), and the form,
with its diff, is drawn from local data, so a clash is found only after the tap, with nothing pushed. The fetch's
addresses are in the plan and on the form with the rest, so the one tap covers them.

The screen cannot prove that what the publisher fetched is upstream's `main`. That is no wider than what it can
already do: it sends the bytes (5.3).

### 5.3 The form, and what the tap authorises

The app draws it: destination, branch (`pidroid/<words-of-title>-<6 hex>`), title, description (from the version's
description and commit messages), the commits (all of them: each one is sent, including anything a later commit
removes again), and the diff one tap away. Below, in the app's voice:

> (GitHub extension, shipped with PiDroid) sends this to **github.com** and **api.github.com** with your saved GitHub
> sign-in, on top of the latest PiDroid source, which it downloads first (about 12 MB). While it runs it can change
> anything those addresses allow in **(destination as typed)** as you. A public repository can be read by anyone.

with the addresses (method and path) folded under "Addresses". One more line says that the assistant can prepare a
fuller pull request, with a test and a ticket. The description the app fills in says that the pull request was made
from the app from the listed commits, and claims no tests.

**The tap authorises what was on screen.** The job's scope is built from the plan value the form showed, never from a
fresh `plan` call at the tap; editing a field plans again and shows the result before the button is enabled. Rust
refuses a plan with an address outside the manifest's `origins` or on a private network. The tap starts a user job
over exactly those method and address pairs plus one new job folder. No card and no grant; the lease ends with the
job. A saved deny of an address still refuses. In the trusted-side split, checking the plan and making the job belong
to the trusted side; the rule of the reserved folder (5.4) stays in the kernel.

The job runs `fetch`, then Rust rebases (5.4), then:

| Rebase result | What happens |
|---|---|
| Every change carried over with the same lines (section 3's "unchanged in the move") | `send` runs. No second tap |
| Lines differ, or some changes are already in `main` | Nothing is sent. The form says "PiDroid has changed since your version. This is your change on the latest PiDroid.", shows the new commits and diff (dropped ones as "Already part of PiDroid"), and waits for a second tap |
| Every change is already in `main` | Nothing is sent: "PiDroid already has this change." |
| A conflict or a merge commit | Nothing is sent: "Your change does not apply to the latest PiDroid. These files clash: …". The screen offers the patch file and says the assistant can bring the change up to date and open the pull request |

The second tap runs `send` with the commits then on screen, under a new job over the same plan and folder; it does not
fetch again. Rust need not check the folder again: no lease but a publish job's own reaches it, between the jobs too
(5.4). `main` moving in between leaves the pull request right, since it is compared from the merge base; it costs a
full upload (5.5).

There is no build or test of the rebased code on the phone: the pull request's CI checks it, and nothing of it runs
here.

**One runner** serves every "a form on a trusted screen starts a user job for an extension", shared with pid-oe8z. The
saved sign-in reaches the job through the same switch pid-h045 has for "use my saved sign-in", limited to the
publisher's own declared secret on its own declared origins. The form's notice is the informed yes (OD-36), so there is
no separate tick.

The notice is needed because Rust cannot tell refs apart inside `git-receive-pack`: the same address that pushes a new
branch can delete one. The extension is untrusted, so Rust's guarantee is where it can send and whose sign-in it uses,
not what bytes it sends.

### 5.4 The rebase and the folder

1. Rust creates the job folder as an empty bare repository under the reserved root for user-job folders,
   `/workspace/.jobs`. One rule in `broker/job.rs` covers the whole root: only a job's own lease reaches its own folder,
   and no grant or other lease reaches anything under it, while the job runs, between jobs or afterwards. So what was on
   screen cannot be changed from a conversation before it is sent. Recursive listings and watches of `/workspace` skip
   the root. The handlers reach the folder through `pidroid:files` `envFs`; there is no new file API. Moving the skill
   fetch and pid-oe8z's jobs onto the root has its own ticket.

   **Limit.** Extensions run in the same JavaScript realm as the job's handler, so "no extension reaches the folder"
   holds between jobs, not against a hostile extension while a job runs: it can interfere with the handler and so act
   through the job's lease or open handles.

   A start removes what jobs left. What was at the root before it was reserved, or is not a folder, moves to
   `/workspace/recovered-jobs`, replacing nothing.
2. `fetch` leaves upstream's tip, shallow (depth 1), at `refs/remotes/origin/main`, with what the publisher's own
   push needs (5.5).
3. Rust reads that repository as untrusted (`git::open_isolated`) and copies, each object checked against its hash
   (`git::missing_objects`, `ImportCaps`), the fetched tip with its tree into a scratch repository of its own, along
   with the version's base tree and commits from the store. Neither the store nor the backup grows.
4. There it cherry-picks `base_commit..commit` onto the fetched tip, with the loop `replay` uses. No history is needed
   on either side, however far `main` is ahead: each pick is a merge of three trees. The whole tree takes part, so
   files outside `runtime-js/src` are carried and clash like any other. The update's build, smoke, overlay and host
   function checks are not run.
5. Rust writes the rebased commits' new objects and `refs/heads/<branch>` into the job folder, as `repo::add_rebased`
   writes into the working copy (plain files, real directories only, never through a symlink).

The job folder and the scratch repository are deleted when the form closes, and swept at start. A conflict, a fetch
that left no tip, or a shortage of disk ends with nothing sent. The walk limits that apply are the existing ones
(`git.rs`, `MAX_WALK_ENTRIES`, `MAX_WALK_BYTES`: memory; PiDroid's tree is about 2,600 files).

The base commit need not be upstream, so a development build works like a release. A commit under the base, such as a
build's "Uncommitted changes" one, is not in the chain and is never sent.

### 5.5 The `github` extension's side

- It imports `isomorphic-git` directly, as the `git` built-in does. That is an npm package, which any extension can
  list in its `package.json`, not a runtime internal, so OD-35 holds. A built-in may not reach into another's folder,
  so it has its own small `http` client over `fetch`, passing the job's `signal`. It does not call the `git` extension.
- `fetch`: `git.fetch` of `ref` from `upstream`, `depth: 1`, `singleBranch`, no tags, then the symbolic ref
  `refs/remotes/origin/HEAD` to `refs/remotes/origin/main`. Measured with the patched isomorphic-git 1.46.0 in Node:
  12.1 MB, 2,864 objects, 2 s, 171 MB peak RSS.
- `send` pushes `refs/heads/<branch>` (no force), then `POST /repos/{upstream}/pulls` with `base: ref`, and returns
  the pull request's `html_url`. What goes up, as measured:

  | Push from the shallow repository | Upload |
  |---|---|
  | Without the `origin/HEAD` symbolic ref | everything, 12.23 MB |
  | With it, remote `main` still at the fetched tip | 11.5 KB, 12 objects |
  | With it, remote `main` moved on | 12.24 MB, accepted |
  | To a fork two commits behind | rejected, "missing necessary objects" |
- **No push rights:** `GET /repos/{target}` says so before anything is pushed. The result suggests
  `target: "<login>/<name>"` (from `GET /user`); the form shows it with "You can't write to owner/name. Send from your
  own copy (a fork) instead", and another tap, with its own addresses, creates the fork
  (`POST /repos/{owner}/{name}/forks`, asynchronous, polled), brings its default branch up to date
  (`POST /repos/{fork}/merge-upstream`, so the fork has the commit the change sits on), pushes there and opens the
  pull request with `head: "<login>:<branch>"`. If `main` moved between the fetch and that sync, the push uploads
  everything or is rejected; a rejection shows with Retry, which starts again from the fetch.
- **Token kind:** a fine-grained token cannot contribute to a public repository its user is not a member of; that
  needs a classic token with `public_repo`. The error says so. The owner pushes to their own repository and is not
  affected.
- **A change under `.github/workflows`** needs the token's workflow permission; GitHub's refusal is shown as it is.
- **Branch exists or a pull request is open:** nothing is forced. The result links the open one; a new branch name
  sends a new one.

### 5.6 Share as a patch file

Core, no extension, no account and no network: a `git format-patch` style mbox of the version's commits, shared through
Android's share sheet (`jsbuild/history/patch.rs`). It is plain git, so no host code. It is on the installed release's
source, not on upstream `main`, since it works offline; `git am -3` carries it forward. A commit that changes no file
is left out; a version with a binary change cannot be shared this way.

### 5.7 Author

Commits keep their author and message, "PiDroid agent <agent@pidroid.invalid>" unless the assistant set another, with
the committer the update's replay writes. GitHub shows the pull request as the user's.

### 5.8 After, offline, and no account

- The returned link is stored in the version's `meta.json` (`published`: publisher, URL, time), checked to be `https`
  on a declared origin. It travels in backups with the version and is copied to the version an update carries it into.
  A failure is shown on the screen with the reason and Retry, and stays until the next try.
- The link opens the pull request in the browser, where its state is. In 2.7.0 the screen shows no open, merged or
  closed state (reading it would run extension code with the saved sign-in without a tap); a follow-up ticket holds it.
- No sign-in saved: the form says the publisher needs it and opens the existing secret card (the app knows the
  declared secret from the manifest). Nothing is planned or sent.
- Offline: the form opens; sending fails at the fetch with "No connection" and Retry.

The pull request covers the whole version. One change out of several is not offered.

### 5.9 The assistant's own pull requests

pid-sfgm holds for these too, and needs no new surface. `agent-docs/docs/own-code.md` ("Send the changes to git")
changes, and the `git` tool description's push sentence points to it: before a pull request, always fetch upstream
`main` (`depth: 1`), branch there, and `cherryPick` the commits after the newest `pidroid-base-*` tag onto it, oldest
first. On a conflict, say which files clash and push nothing until the user has agreed a resolution; if the result's
lines differ from what was installed, show the user before pushing. The push and the pull request raise their usual
cards. Installing a change stays on the installed source and offline.

## 6. New surface

- Manifest key `pidroid.publish` (`label`, `origins`, `secret`).
- Extension object key `publish` (`plan`, `fetch`, `send`) and the types `PublishInput`, `PublishPlan`,
  `PublishResult`; the input's `repo` folder, a bare repository.
- Host calls into the runtime for the three handlers (beside pid-h045's `runSettings`), with a lease name
  `publish:<extension>`: empty for `plan`, a user-job scope for the others.
- Stored data: `GenMeta.published`. The job folder and the scratch repository are temporary.
- UI API: publisher list, publish form, send (with the rebase result and the new diff) and close.
- A reserved root for user-job folders, `/workspace/.jobs`, where only a job's own lease reaches its own folder (5.4).
- No new permission, verb, grant kind, `pidroid:*` export, host function or import-map entry.

Nearest existing mechanisms not reused: the approval card (answers a tool call in a conversation; ye08 asks for one
tap on a form); slots and settings pages (pid-h045: the extension draws them, and it has no commits to draw); the
`git` tool (calling one extension from the core or from another is what OD-35 rules out); `registerProvider` (same
pattern, wrong shape). pid-oe8z's `askAddress` form is the closest: it also collects typed input in the app and starts
a user job. It differs in who starts (a core screen, not the extension's page) and in the addresses (planned from the
input, not "everything under the typed one"). The two share one runner (5.3).

## 7. Build order

The publisher calls need pid-h045's `call_handler` and `runHandler` (5.1). The first two PRs need neither, nor does
the reserved root (plan: `docs/superpowers/plans/2026-12-31-pull-request-groundwork.md`).

| PR | Content | Needs |
|---|---|---|
| 1 | The reserved root for job folders in `broker/job.rs` (5.4, step 1) | nothing |
| 2 | The rebase (5.4, steps 3 to 5) in `jsbuild`, with the cherry-pick loop shared with `replay` and the comparison shared with `history.rs`; tests with local repositories | nothing |
| 3 | The assistant path (5.9): guidance and tool description, checked on an emulator against the mock GitHub server | nothing |
| 4 | The publish contribution: manifest key, the three handlers, the job runner and folder, `published`, UI API; tested with an example publisher | pid-h045's first PR, PRs 1 and 2 |
| 5 | The form and the `github` implementation; emulator with the mock GitHub server, then one real check (closes pid-ye08 and pid-sfgm) | PR 4 |

Before PR 4, a spike on an emulator, since it can change the design: the depth-1 fetch stays within QuickJS's limits
on long-running JavaScript (the `git` built-in replaces isomorphic-git's receiving code for large repositories), and
the same uploads against real GitHub.

## 8. For the owner

1. **One tap gives the extension write access to the whole destination repository while it sends** (5.3). Recommend
   accepting it, with the sentence on the form: narrowing it to one branch needs Rust to read git's push protocol.
2. **Commits keep "PiDroid agent" as author** (5.7). Recommend keeping it, as an app update does.

## 9. Not verified

The fetch and push figures (5.5) come from a run in Node; QuickJS limits and real GitHub are not measured. Also not
verified: fork creation, `merge-upstream`, pushing to a fork and the token limits against GitHub (`docs.github.com` is blocked in cloud sessions, so confirm before the copy is written);
release notes of isomorphic-git after the pinned 1.46.0 (npm's latest is 1.47.3).
