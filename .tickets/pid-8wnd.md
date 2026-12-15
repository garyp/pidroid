---
id: pid-8wnd
status: open
deps: []
links: []
created: 2026-12-15T15:38:54Z
type: chore
priority: 3
tags: [core, runtime-js, ui, review]
---
# Conversation folder: small review leftovers

Deferred minors from the final review of the conversation-folder work (spec docs/superpowers/specs/2026-12-15-pidroid-v2-conversation-folder-design.md):
- The Folder row shows /workspace when the real folder is unknown (no agent reported yet, or Rust refused the stored value in ui/conversation.rs agent_from). Show it as unknown instead.
- runtime-js harness-adapter checkFolder reports a permission refusal as 'is not a folder'; report the broker's reason.
- Agent::create_conversation_in and Agent::set_conversation_folder (core/pidroid-core/src/agent.rs) rely on App to call check_folder; check there too so every caller is covered.
- folder_choices swallows read errors other than NotFound; log them.

