---
id: pid-avjf
status: open
deps: []
links: []
created: 2026-12-30T01:38:58Z
type: feature
priority: 2
parent: pid-4lgq
tags: [limits, owner-observations, ui, android, ux]
---
# Show progress for "Adding files…" and let the user stop it

Since attachments lost their size and count caps (pid-7l5s), staging picked files can take a long time. The composer shows only the line 'Adding files…' (ui/lib/composer.dart): no progress and no way to stop it. Product manager: a 454 MB video is where the user wants Stop. The copy is in ui/android/app/src/main/java/app/pidroid/Attachments.kt (stageAll).

## Acceptance Criteria

A long add shows how far it is and can be stopped; stopping leaves no staged copy behind and says which files were not attached.

