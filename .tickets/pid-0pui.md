---
id: pid-0pui
status: closed
deps: [pid-40lr]
links: [pid-7tsu, pid-tfxo]
created: 2026-12-26T08:41:01Z
type: feature
priority: 2
parent: pid-2jly
tags: [runtime-js, core, security, ux, owner-observations, conversation-and-approvals]
---
# Let web_search answer mode open pages as an option the agent sets, shown on the card

Owner, 2026-12-26, on the 2.2.0 release notes. 2.2.0 sends web_search_options.external_web_access: false in answer mode, so Tinfoil's server takes the page-opening tool away from its model (enforced by Tinfoil's router per https://docs.tinfoil.sh/guides/web-search.md; not tested with a real key). The owner: 'I worry it really handicaps the functionality of the answer mode to add that limitation.' The coordinator proposed letting answer mode open pages again, with the card saying so and the result listing the pages opened; the owner: 'That sounds good. Maybe even make this an option on the search tool, so the agent can choose the level of exposure (and with the approval card mentioning it as you suggested)?'

Wanted (runtime-js/src/builtins/tinfoil/websearch.ts and its approval request):
- web_search gets an option, for answer mode, that lets Tinfoil's model open web pages. Default when the agent does not set it: off, as 2.2.0 behaves, so a permission saved on 2.2.0 keeps meaning what it meant (product manager's choice).
- With the option on, the approval card says in plain words that Tinfoil's service may open web pages the user will not be asked about, and that PiDroid cannot check them beforehand.
- A lasting Allow given for searches without page opening does not cover a search with it, including any saved on 2.2.0; the card says which kind an Allow covers. A lasting Allow for searches with page opening is offered like any other (owner decision 36).
- The result lists the pages Tinfoil opened. Start by confirming, with the docs and a real key (see pid-tfxo), that the endpoint PiDroid uses reports opened pages (open_page items on the Responses API; event markers on ours). If it does not, say so on the card instead and tell the product manager.
- The tool description explains the trade-off, so the agent turns the option on only when search excerpts are not enough, and tells the user the truth about when they are asked (pid-7tsu).

Remaining risk to state in known limits: a malicious page could lead Tinfoil's model to put details of the search into an address it opens; Tinfoil screens pages for injected instructions but does not check addresses for personal data.

## Acceptance Criteria

The agent can ask for an answer-mode search that may open pages; its card says so; a lasting Allow for plain searches (also one saved on 2.2.0) does not cover it; the result lists the opened pages if the service reports them. Shown on a run.cloud emulator against the mock, with a release-note line and a known-limits entry.


## Notes

**2026-12-26T18:16:58Z**

Release note: "Tinfoil's answer-mode web search can open web pages when the assistant asks for it. Its approval card says so, a permission given for searches does not cover it, and the result lists the pages opened." Plan: docs/superpowers/plans/2026-12-26-search-page-opening.md.
Unconfirmed, no real Tinfoil key (pid-tfxo): that the service opens pages with external_web_access true and reports them in open_page markers on /v1/chat/completions with stream false (taken from docs.tinfoil.sh/guides/web-search.md and tinfoilsh/confidential-model-router toolruntime; tested against the mock only).
Limit: Rust checks the request the runtime declares, not the sealed body: pid-psbi.

**2026-12-26T18:38:24Z**

2026-12-26: emulator journeys set_key_boots, web_search_asks_first passed (2 of 2) against the mock: the page-opening search's card shows and Deny ends the call. The page list is shown by runtime-js tests only: the device has no mock enclave to answer a search.

**2026-12-26 (review fixes)**

A search that opens pages sends max_fetch_chars 20000, since the router's markers carry each page's text in
sources[].snippet (confidential-model-router toolruntime/events.go), and reads an answer of up to 16M characters.
Not tried against the real service (pid-tfxo).
