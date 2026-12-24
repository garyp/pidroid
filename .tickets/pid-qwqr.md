---
id: pid-qwqr
status: in_progress
deps: []
links: []
created: 2026-12-20T07:42:02Z
type: bug
priority: 1
parent: pid-40lr
tags: [runtime-js, tooling, owner-observations, daily-reliability]
---
# An existing pull request cannot be updated

Owner report (2026-12-19): after a pull request was opened, there was no way to update it. In this session the PR grew from one ticket to five, but its title and description still said it filed the first one; pushing with a new `pullRequest` title/body failed because a PR already existed for the branch (GitHub answered 422 Validation Failed, reported as "The push succeeded but the pull request was not opened"). The user had to paste the new title and body into the PR by hand.

Wanted: the agent can update an existing pull request's title and description through the same trusted git path that opens one, with the same credentials and approval, and get a clear result. Opening a pull request for a branch that already has one should either update it or say plainly that it exists (with its URL), not fail with a validation error.

Open questions: whether an update should be its own tool/argument or happen on a push that supplies `pullRequest`; whether comments and reviews belong in scope or only the PR's own metadata for now.

Pointers: the git built-in's pull request code is runtime-js/src/builtins/git/pull-request.ts, called from index.ts; it opens a PR and has no update path. Check the current GitHub REST docs and whether pi-coding-agent or another upstream tool already covers updating.

Acceptance: after changing a PR's contents, the agent can set a new title and body and reading the PR shows them; no duplicate PR is created; a push that names a pull request for a branch that already has one reports the existing PR's URL; the operation uses the saved GitHub token and asks for approval as opening one does.

## Notes

**2026-12-24T15:46:39Z**

Product decision (2026-12-24): updating a pull request is an explicit action; a push that names a pull request for a branch that already has one reports the existing URL.
