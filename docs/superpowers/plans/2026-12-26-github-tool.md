# A GitHub tool apart from git (pid-gbuu, pid-2jgo)

Owner, 2026-12-26: separate the GitHub features from the `git` tool. Opening a pull request shows one card.

## Design

- A built-in extension `github` (`runtime-js/src/builtins/github/`) with one deferred tool, `github`. It imports
  nothing from the `git` built-in, and `git` nothing from it (owner decision 35).
- `git` talks the git protocol to any host. It keeps the github.com sign-in for pushes: that is transport.
- `github` talks to `api.github.com` and never reads a folder or pushes. It takes explicit arguments: `op`
  (`openPullRequest`, `updatePullRequest`, `findPullRequest`), `repository` (`owner/name`), `head`, `base`, `number`, `title`, `body`.
  `base` is required, so opening needs no request to find the default branch.
- Opening is one request (`POST /repos/<owner>/<name>/pulls`), so one card. A 422 (for example the branch already
  has an open pull request) is returned as GitHub said it, with no second request to look the pull request up.
- The requests are the ones `git` declared before (same method and address, unmarked), so saved grants and denials
  apply unchanged: a grant is stored by request, not by tool.
- `git` refuses `args.pullRequest` and `op: "updatePullRequest"` before doing anything, naming the `github` tool, and
  declares nothing for such a call. Old schedules, skills and calls waiting across the update get that message.
- This reverses D9 of `specs/2026-12-16-pidroid-v2-git-source-editing-design.md`: there the removed `github` built-in
  exported source through the API; this one only handles pull requests. Installing an own-code change needs neither
  tool (owner decision 34).

Upstream: the REST parameters are `pulls/create` (`head`, `base`, `title`, `body`; 201, 422) and `pulls/update`
(`title`, `body`; 200) as `@octokit/openapi-types` 30.0.0 declares them.

## Tasks

1. `github` built-in with its tests; `git` loses the pull request code.
2. Guidance: `own-code.md`, `agent-docs/README.md`, the tickets skill, `source-edit`'s text.
3. Journey `share_own_change` opens and updates the pull request with `github`.
