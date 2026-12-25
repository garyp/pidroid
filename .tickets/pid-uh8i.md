---
id: pid-uh8i
status: open
deps: []
links: [pid-tv97, pid-mbyo]
created: 2026-12-25T13:02:45Z
type: feature
priority: 3
tags: [security, ui, runtime-js]
---
# List an extension's hooks and wrapped tools on the install card

The install card lists capabilities, providers, files and the diff, not the beforeTool hooks or wrapTool targets an extension brings (ui/lib/trusted/extension_card.dart). Also, the extension test sandbox composes wraps as Pi Durable does, so an author learns that a wrap of another tool loses its execute only from the warning in Settings after installing. Follow-up of pid-tv97, docs/superpowers/plans/2026-12-25-approved-input-binding.md.

