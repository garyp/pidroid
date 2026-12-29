---
id: pid-933s
status: closed
deps: []
links: []
created: 2026-12-29T13:47:43Z
type: task
priority: 1
tags: [owner-observations, design]
---
# Audit arbitrary limits and remove or re-base them

Owner (2026-12-29): there are many arbitrary limits in the app. Limits should mainly stem from environmental constraints (free storage, RAM and the like); features should scale to those, e.g. git clone should stream rather than hold everything in memory. Audit the limits that can be safely removed or moved to a lower-level resource. No limit changes in this ticket.

## Acceptance Criteria

A full list of limits with value, behaviour when hit, origin, resource protected and verdict; follow-up tickets filed for the changes worth making.


## Notes

**2026-12-29T13:53:43Z**

Audit at docs/superpowers/references/2026-12-29-limits-audit.md: 239 entries. Follow-ups are the children of pid-4lgq.
