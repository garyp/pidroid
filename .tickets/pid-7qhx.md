---
id: pid-7qhx
status: open
deps: []
links: []
created: 2026-12-29T17:54:58Z
type: feature
priority: 3
parent: pid-4lgq  # Limits come from the environment
tags: [ui, limits]
---
# Fold the composer's attachment chips when there are many

With no cap on attachments per message (pid-7l5s) a draft can hold hundreds of files. The composer (ui/lib/composer.dart) lays out one chip each in a Wrap that scrolls inside a quarter of the screen: it stays usable, but the list is long to scan and every chip is built. Consider folding many chips into one line that opens to the list (owner decision 37, show only what the situation needs).

## Acceptance Criteria

A draft with hundreds of attachments shows a short summary by default, and each file can still be seen and removed.

