---
id: pid-c3pu
status: open
deps: []
links: []
created: 2026-12-15T15:08:04Z
type: chore
priority: 3
tags: [runtime-js, security, upstream, tooling]
---
# Drop the zod advisory ignore once a2ui moves to zod 4

`scripts/test.sh` (npm-audit section) ignores GHSA-mrhx-c7xc-m3w5: zod 3.x, which `@a2ui/web_core` and `@a2ui/agent`
pin (`^3.25.76` up to web_core 0.18.0 and agent 0.4.0). The fix exists only in zod 4.6.6, in zod 4 core; zod has no
fixed 3.x and its `zod/v3` code is unchanged.

Reviewed 2026-12-15: unreachable in PiDroid. The advisory needs an upper size limit (`max`, `length`, `size`) on an
array, map or set; a2ui's schemas set none (only `ComponentsListSchema` `.min(1)`), and runtime-js imports no zod
itself. An override to zod 4 is not safe: web_core uses the zod 3 API from the `zod` root, along with
`zod-to-json-schema`.

At each a2ui upgrade, check its zod dependency and grep its schemas for upper size limits on collections.

## Notes

**2026-12-27T02:27:56Z**

2026-12-27 (pid-3l7q): web_core 0.19.1 went back to zod ^3.25.76, so upgrading to it (pid-4ny3) does not clear the advisory. The NPM_AUDIT_IGNORE text in scripts/test.sh that says 0.19 moves to zod 4 is stale now.

**2026-12-27T03:20:00Z**

web_core 0.19.1 and agent 0.4.1 (pid-4ny3) still use zod 3. PiDroid's two catalog documents declare no `maxItems` or other upper size limit on a collection, so the advisory stays unreachable.

**2026-12-30T11:06:40Z**

2026-12-30: Dependabot alert 1 reports this advisory. Rechecked main and v2.5.0: the review above still holds, so no dependency change. zod 3 has no fixed release, and the latest @a2ui/web_core (0.19.1) and @a2ui/agent (0.4.1) still use it; forcing zod 4 would break web_core, and 4.6.6 leaves its zod/v3 code unchanged. web_core's catalog loader builds schemas from catalog documents, so at a catalog change or a2ui upgrade check PiDroid's catalog documents for maxItems too.
