---
id: pid-4w3g
status: open
deps: []
links: []
created: 2026-12-17T19:28:08Z
type: task
priority: 3
tags: [core, runtime-js, design, owner]
---
# Decide: keep the JS runtime always awake and keep conversation data in Pi Durable documents

Owner, 2026-12-17, during the Phase 8 design: Phase 8 stores extension slot surfaces in Rust (like Home pins) so they show while the runtime is suspended. The owner wonders whether the better long-term strategy is to keep the JS runtime awake always, since it powers a key part of the app, and keep conversation-related data in Pi Durable documents (defineDoc) that the UI watches. That is one universal mechanism every conversation has, instead of custom Rust storage per feature (pins, slots, ...). Upstream: pi-durable README, 'Own documents' (defineDoc, tx.doc, harness.watchDoc, deferred persistence).

To weigh: battery and memory of a always-running QuickJS child process; Android's background limits on the foreground service; what the isolated-process crash wall and restarts mean for an always-on runtime; which Rust stores (surfaces.db pins, Phase 8 slots, conversation metadata) would move. Figure out later (owner).

