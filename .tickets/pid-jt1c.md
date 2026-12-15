---
id: pid-jt1c
status: open
deps: []
links: []
created: 2026-12-15T03:56:24Z
type: chore
priority: 4
parent: pid-0bg8
tags: [ext-providers, review]
---
# Cache current_ext_providers across UI pushes

Final review (2026-12-15): ui_conversation_fn (core/pidroid-core/src/agent.rs, near the UI push) runs current_ext_providers on every UI push: a SQLite query plus manifest decoding for every stored version. Cache it by ExtensionStore::generation(). Performance only; measure push frequency first.

