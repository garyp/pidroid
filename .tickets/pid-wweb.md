---
id: pid-wweb
status: open
deps: []
links: [pid-pviu, pid-97de]
created: 2026-12-18T15:05:50Z
type: bug
priority: 1
tags: [ui, ux, core, owner-observations]
---
# Composer Stop is global: a running turn in one conversation blocks sending in every other

Owner report (2026-12-18): "It seems that if the agent is doing work in any conversation, then the composer in all other conversations shows the stop button instead of the send button next to the input box. That should be per conversation state, and I should be able to send a message in one conversation without stopping the agent that's running in another conversation."

Repro: start a long turn in A, switch to B; B's composer shows Stop and will not send. Pressing Stop from B also stops A, not only B's button being wrong.

Pointers: the composer's sending state is one shell-wide value (ui/lib/composer.dart, ui/lib/shell.dart), and Gateway.stopTurn() takes no conversation: api::stop_turn() calls App::stop_composer_turn (core/pidroid-core/src/ui/api/mod.rs, core/pidroid-core/src/ui/app.rs), which stops every running composer submission. A per-conversation Agent::stop_turn(conversation) already exists, and UiLive.busy is already per shown conversation. Gateway.submit also has no conversation id and resolves its target in Rust at submit time, so a send started in one conversation can land in another if the shown conversation changes first.

Wanted: Send/Stop reflect the conversation being looked at. A turn in A leaves B showing Send, and sending in B runs there while A continues. Stop affects only the conversation it is pressed in (a no-op if that conversation is idle), and a send goes to the conversation shown when Send was tapped, never another.

Acceptance: with A running, B shows Send and can send while A continues; Stop in B with B idle does nothing to A; Stop in the running conversation stops only it; switching back to A shows Stop while it runs; a send cannot land in another conversation.

