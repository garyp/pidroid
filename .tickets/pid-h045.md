---
id: pid-h045
status: in_progress
deps: []
links: []
created: 2026-12-28T10:34:21Z
type: feature
priority: 2
tags: [core, ui, design, owner-observations, release-2-7]
---
# Settings pages defined by extensions

Owner's idea, 2026-12-28: "it might be nice to allow settings screens defined by extensions in the future". An extension declares a page that appears under Settings, drawn by the app from the extension's data (A2UI surfaces, as elsewhere), so features like skills need no settings screen of their own in the core. Product works out requirements first: what a page may show and do, how it is marked as the extension's, and what stays on trusted screens only (owner decisions 13 and 37). Check pid-la9h and pid-hjg7, which want provider settings. Source: the owner's questions on the 2.4.0 changelog (2026-12-28) and the software architect's answers, project files architecture/2.4.0-owner-questions-answers.md, section 6.

## Acceptance Criteria

Requirements and a design accepted by the owner; then build tickets.


## Notes

**2026-12-28T13:05:10Z**

2026-12-28, from docs/superpowers/specs/2026-12-28-reviewed-change-design.md section 4.4: settings page handlers need a file environment, so an extension's page can read its reviewed folder.

**2026-12-28T19:43:00Z**

2026-12-28: the design is written now, during 2.5.0; the build stays in 2.6.0.

**2026-12-28T19:47:39Z**

2026-12-28: design written and reviewed by the software architect: docs/superpowers/specs/2026-12-28-extension-settings-pages-design.md. The coordinator chose one list under Settings > Extensions (section 10). The product manager agreed the design. Cut build tickets for steps 1 and 2 after the owner has seen the summary and new surface.

**2026-12-29T13:49:26Z**

2026-12-29, owner decision 40: the 128 KiB limit on one settings slot entry stays for 2.6.0 as a guard on untrusted extensions' stored surfaces; the design must say what it protects (the policy database and the size of one message to the app) and why 128.

**2026-12-29T17:16:23Z**

Owner observation, 2026-12-29: "What do you think of having the extension register the document schema that it uses for its settings? That would allow the runtime to associate the document with the extension and clean it up later. And perhaps there are other benefits from knowing the schema that the extension is using for its settings?" Taken: the amendment at the end of docs/superpowers/specs/2026-12-28-extension-settings-pages-design.md (manifest key pidroid.documents, optional JSON Schema, not enforced on writes). In 2.7.0: deleting an extension offers "Also delete its saved settings", off by default; saved settings are named by extension; the update card says when a declared document is added or removed. Later, to ticket when the build tickets are cut: a simple settings page drawn by the app from the schema; a power-user view of raw saved settings; the assistant changing a setting through an approved path. removeItem leaves the settings catalog.

**2026-12-29T18:27:14Z**

2026-12-29, from pid-fixt's design (agreed with the architect): each run of a settings-page handler needs its own task id. With one id for the page, leaving the page would also withdraw the card of a job the page started that is still running.
