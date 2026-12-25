---
id: pid-ntj9
status: closed
deps: []
links: []
created: 2026-12-25T14:46:05Z
type: feature
priority: 1
parent: pid-40lr
tags: [daily-reliability, core, runtime-js, ux, security]
---
# Offer a lasting Allow of their own on the ask-every-time cards (page fetch, force push)

Owner principle (2026-12-25): 'As a general principle, the user should be trusted. So, for example, a user-selected model shouldn't be locked down more than a pre-screened model that ships with the app. As long as the user has the necessary information to make an informed decision, their choices are as trusted as the app's default choices.'

Two 2.2.0 cards go against it: the Tinfoil page fetch card (pid-0g0f, PR #207) and the git force push and remote delete card (pid-yh90, PR #184) offer Allow once only, so the user cannot choose to stop being asked. The owner's request for force push was a separate approval ('gate forced pushes specifically behind a approval', 2026-12-14), not a ban on a lasting choice.

Keep what those changes fixed: a broader grant (web search, an ordinary push, the whole site) must never cover these requests, and nothing but the user's own answer on this card may grant them (no notice, no request_grant). Add: the card offers a lasting Allow that covers only this kind of request, and says in plain words what it will cover from then on, e.g. 'Always: fetch any page through websearch.tinfoil.sh without asking; the service may follow redirects PiDroid cannot check' and 'Always: force push or delete branches at <repo> without asking; this cannot be undone'. The user can remove it in Settings like any other grant. Product decision by the product manager thread, 2026-12-25.

## Acceptance Criteria

On both cards the user can pick a lasting Allow whose text says what it covers; after it, the same kind of request runs without a card, and a search grant, an ordinary push grant or a site-wide grant alone still asks. Grants from 2.1.0 still do not cover either. The grant shows in Settings and can be removed. Shown on a run.cloud emulator, with a release-note line.


## Notes

**2026-12-25T17:24:59Z**

Built on claude/project-thread-829zad. Both cards offer Once, This conversation, 1 hour and Always; the journey web_search_asks_first passed on a run.cloud emulator (x86_64, mock model, 2/2) and both cards were pictured there. Release note: 'The page fetch and force push cards can now be allowed for a conversation, an hour or always. The card says what that covers, and you can remove it in Settings.'
