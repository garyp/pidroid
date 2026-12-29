---
id: pid-6d6n
status: open
deps: []
links: [pid-hf9g]
created: 2026-12-29T12:36:10Z
type: feature
priority: 2
tags: [release-2-6, runtime-js, core, design]
---
# Give Date, Intl and Temporal the phone's time zone and retire pidroid:time

Time has a full web fit, so make the standard APIs right in the engine. Give the engine the phone's zone and its rules, updated when the zone changes. Start with Date's local methods and Intl.DateTimeFormat().resolvedOptions().timeZone, which npm date libraries rely on; then decide on Temporal (check whether the bundled QuickJS has it, and the size of a polyfill). Then remove pidroid:time or cut it to what the standards lack, with a migration note for extensions (the calendar built-in uses it). A replayed run must still see the same time (api.now() is the rule for durable code). The largest of the four changes; needs a design first.

Owner (2026-12-29): "I think we should prefer web APIs, especially those that are standardized for server runtimes also. But even ones that haven't been standardized yet for server runtimes should still be prioritized. But we should do so only to the extent that it makes sense for what we're building. If there isn't a good fit with a web API, but there is a good Node API, then I think it's fine to use that. And if neither fits, then of course it's also always okay to have a custom API. Especially if we have requirements such as streaming that the upstream APIs do not support. Consistency is also important. [...] In a situation like that, I'd rather just provide our own custom API that has a consistent surface for all compression or all hashing, rather than split functionality across a mishmash of web, node, and custom APIs."

Source: the software architect's note of 2026-12-29 (project files, architecture/extension-api-choice-decision.md, sections 3 to 5).

## Acceptance Criteria

Local time is right through the web APIs, and pidroid:time is removed or cut down, with the migration in the guide and release notes.

