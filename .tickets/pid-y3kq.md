---
id: pid-y3kq
status: open
deps: []
links: []
created: 2026-12-28T22:06:44Z
type: bug
priority: 3
tags: [runtime-js, review, release-2-7]
---
# Take the large git job when the server answers, not while its request waits for approval

uploadPackHttp in runtime-js/src/builtins/git/iso.ts takes the runtime's one large job (largeJob in pace.ts) before it sends the request. If the request waits for the user's approval, every other clone and fetch waits too. Take the job once the answer starts, and see that a server whose answer waits meanwhile does not time out. Found by the code review of PR 366 (by reading).

A push of more than 50,000 objects does the same (code review of PR 448, by reading): `enlarge` in `runtime-js/src/builtins/git/index.ts` takes the large job before the POST and keeps it until the call ends. When the call has no `args.url`, the POST can raise its card then, and every clone and fetch waits for the answer.

## Acceptance Criteria

A clone runs while another one's request, or a large push's, waits for its card, and two packs are still never received at once.

