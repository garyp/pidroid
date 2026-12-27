---
id: pid-psbi
status: open
deps: []
links: []
created: 2026-12-26T18:16:54Z
type: task
priority: 2
tags: [security, core, tinfoil, conversation-and-approvals]
---
# Let Rust check what a Tinfoil request asks for, which is sealed before egress sees it

Request bodies to inference.tinfoil.sh and websearch.tinfoil.sh are sealed (EHBP) in JavaScript (runtime-js/src/builtins/tinfoil/enclave.ts), so Rust egress cannot read them. Permissions that split on the body therefore rest on the gate declaration the JavaScript makes (owner decision 13 asks for Rust as the boundary): a page-opening web search (web_search_options.external_web_access) against a plain one (pid-0pui), and a page fetch against a search (pid-0g0f). Changed runtime code could send either under a plain-search permission, or add web_search_options, which opens pages by default, to an ordinary Tinfoil model call, which raises no card. Closing this needs Rust to seal every Tinfoil request itself (HPKE; a widely used crate) and check the plaintext, and to refuse bodies sealed elsewhere. Design first; needs the product manager's call on whether it is worth it.

## Acceptance Criteria

A decision, and if it is to be done, egress refuses a Tinfoil request that asks for page opening without the matching permission.


## Notes

**2026-12-27T02:38:15Z**

2026-12-27: the owner's direction is now that the core holds no extension-specific code and had the git push check removed from Rust (pid-2qwm). A Rust check of Tinfoil's sealed body goes against that; revisit or close with the architect when pid-nwc3 is designed.
