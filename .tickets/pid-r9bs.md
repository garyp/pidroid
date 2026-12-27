---
id: pid-r9bs
status: open
deps: []
links: []
created: 2026-12-25T23:51:57Z
type: bug
priority: 2
tags: [runtime-js, ux, release-2-4]
---
# Say which pull request is being edited when updatePullRequest gets no url

Found on an emulator (pid-kvo8). updatePullRequest without args.url (origin's address is used) declares no network request up front (runtime-js/src/builtins/git/index.ts updateRequests), so the PATCH card is raised at request time with no 'The agent says' account. It still shows the PATCH address. With args.url the card says 'Update pull request #N of owner/repo'.

## Acceptance Criteria

The card of an edit without args.url carries the same account.

