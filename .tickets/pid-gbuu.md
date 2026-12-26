---
id: pid-gbuu
status: closed
deps: [pid-40lr, pid-adkm, pid-jbtb]
links: [pid-2jgo]
created: 2026-12-26T08:17:36Z
type: feature
priority: 2
parent: pid-2jly
tags: [runtime-js, core, ux, design, owner-observations, conversation-and-approvals]
---
# Move the GitHub features out of the git tool into a GitHub tool of their own

Owner, reviewing the 2.2.0 release notes (2026-12-26): 'I think it'd be useful to separate GitHub features from the git tool into a separate GitHub tool.'

Today the git tool (runtime-js/src/builtins/git/index.ts) also opens a pull request on push (args.pullRequest) and updates one (op updatePullRequest), with the GitHub token. Wanted: git stays plain git (clone, commit, push and so on, to any host), and a separate GitHub tool holds what talks to GitHub's API: open and update a pull request now, with room for more later.

Design first, with the architect's view (thread 'Set architecture rules for new work'): whether the GitHub tool is a standalone extension (owner decision 35), what happens to approvals and lasting grants saved on 2.2.0 for the pull request requests, how the agent's own-code guidance and the tickets skill change (they tell the agent to push with args.pullRequest), and offline self-modification staying independent of it (owner decision 34). Plan it together with pid-2jgo (one card instead of about six for opening a pull request), which touches the same requests, and after pid-jbtb (the journey against a stand-in GitHub) so the move is covered by a test.

Not a release gate for 2.3.0: it goes in if the design is contained, otherwise it moves to the next release.

## Acceptance Criteria

Pull request features are offered by a GitHub tool, not the git tool; pushing and the other git commands work without it; permissions saved on 2.2.0 still apply or the user is told once; the agent's guidance uses the new tool. Shown on a run.cloud emulator, with a release-note line.


## Notes

**2026-12-26T08:20:38Z**

Architect's view (2026-12-26, read from main at 1e0e8945, nothing run). It fits, and it is contained enough for 2.3.0.

**Boundary.** A standalone built-in extension `github` in `runtime-js/src/builtins/github/`, with one deferred tool, `github`. `git` talks the git protocol to any host; `github` talks to `api.github.com` and never touches a repository folder or pushes. Neither imports or calls the other.

- `github` takes explicit arguments: `op` (`openPullRequest`, `updatePullRequest`), `repository` as `owner/name`, `head`, `base`, `number`, `title`, `body`. It has no `dir` and does not read `origin`; the agent reads the remote with `git`. `base` is required, so no request is needed to find the default branch.
- `git` loses `args.pullRequest`, `updatePullRequest`, `planPullRequest` and `pull-request.ts`. It keeps the github.com sign-in for pushes: that is transport, not a GitHub feature.
- The agent pushes first, then opens the pull request, as two calls. A failed pull request then never blurs whether the push happened.
- The GitHub token stays a core secret bound to both origins; each tool sends only its own placeholder. No Rust logic, schema or token change (one comment in `secrets/presets.rs` names the git tool).
- Wiring is the same as any built-in's: `harness-adapter.ts`, `derived.ts`, its own `package.json` with its tool view.
- This reverses D9 of the 2026-12-16 git source editing design, which removed an earlier `github` built-in. The design should say so. That one exported source changes through the API; this one only handles pull requests.

**Saved permissions.** They keep applying, with no migration and no new question. A grant is stored by verb, path, match kind, scope and conversation, not by tool (`broker/grants.rs`). This holds only if the new tool sends the same requests, unmarked: `POST https://api.github.com/repos/<owner>/<name>/pulls` and `PATCH .../pulls/<number>`. Do not mark them with `alwaysAsk` or `readsPages`: a plain grant does not cover a marked request, so users would be asked again. Saved denials carry over too. Push and force-push grants are untouched. Add a test that a grant and a denial saved through `git` on 2.2.0 decide the same request from `github`.

A call waiting on its card during the update does not carry over. `git` must refuse `args.pullRequest` and `updatePullRequest` before it pushes anything, with a message that names the `github` tool. That also covers old schedules, prompts and skills that use the old form.

**Required before adding any built-in: a name clash.** An installed extension already called `github` becomes a reserved name. `ExtensionStore::query` then fails for the whole list, because `to_version` returns an error for that row and `query` collects them all, so by my reading one clash stops every installed extension from loading. Make a clash affect that extension only: keep its data, leave it off, and tell the user once. File it as its own ticket that blocks this one, and reproduce it first. A tool named `github` in another extension is a separate, already handled case.

**Guidance.** Change `own-code.md`, `agent-docs/README.md`, the tickets skill and the text in `source-edit/index.ts`. That last one should point to `own-code.md` for sharing rather than name either tool's arguments. Proposing and installing a change must not mention or need `github` (owner decision 34); a test that the own-code flow works with the `github` built-in absent would show it.

**With pid-2jgo and pid-jbtb.** Order: pid-jbtb, then the name clash fix, then this with pid-2jgo.

- Opening a pull request becomes one request and so one card. When the branch already has one, GitHub answers 422: return that and suggest updating it, rather than looking it up with a second request.
- The push keeps its own cards (its two github.com requests, plus the folder where not already allowed). Putting several requests on one card is a change to the approval core, since the gate files one approval per request. Leave that out of this ticket. If one card for push and pull request together is wanted, it needs its own design in a later release.
- pid-2jgo's text describes the removed `open_pull_request` tool and needs updating. GitHub's REST docs were not reachable from my session, so check the create and update calls against them.
- pid-jbtb's journey uses `args.pullRequest`, so this ticket updates its steps. Its mock server should not need to change.

**Release.** Keep it in 2.3.0, not as a gate. Move it out if the design grows to grouping requests on a card, or to more GitHub features than opening and updating a pull request.

**2026-12-26T17:45:09Z**

Done: the github tool (openPullRequest, updatePullRequest), one card per change. share_own_change passes on a run.cloud emulator (4 git cards, 2 github).
