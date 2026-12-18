---
id: pid-z0h7
status: closed
deps: [pid-xefg]
links: [pid-dk3l, pid-1lcd]
created: 2026-12-13T15:15:41Z
type: bug
priority: 2
external-ref: gh-113
tags: [phase-7, core, security]
---
# Attribute extension calls from the gate record, not a caller-claimed ext id

ext_propose (pre-existing), open_pull_request and js_overlay_export (export_overlay.rs) accept the extension id the caller claims; only the lease's tool name is checked. Impact is low today (one untrusted runtime, the user's card is the boundary, the data is non-secret), but attribution should come from Rust's record of the call. The final review suggests fixing it with Phase 8's extension surfaces (M9 and the carried ext_propose item).


## Notes

**2026-12-18T15:53:58Z**

Fixed by Phase 8 Task 1 (bff14dd, edfb579): ExtTools table, Broker::lease_ext, attributed_ext in ext_propose, ext_edit and surface_apply. open_pull_request and js_overlay_export do not exist in the tree.
