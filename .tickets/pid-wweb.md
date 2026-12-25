---
id: pid-wweb
status: closed
deps: []
links: [pid-pviu, pid-97de]
created: 2026-12-18T15:05:50Z
type: bug
priority: 1
parent: pid-40lr
tags: [ui, ux, core, owner-observations, daily-reliability]
---
# Composer Stop is global: a running turn in one conversation blocks sending in every other

Owner report (2026-12-18): "It seems that if the agent is doing work in any conversation, then the composer in all other conversations shows the stop button instead of the send button next to the input box. That should be per conversation state, and I should be able to send a message in one conversation without stopping the agent that's running in another conversation."

Repro: start a long turn in A, switch to B; B's composer shows Stop and will not send. Pressing Stop from B also stops A, not only B's button being wrong.

Pointers: the composer's sending state is one shell-wide value (ui/lib/composer.dart, ui/lib/shell.dart), and Gateway.stopTurn() takes no conversation: api::stop_turn() calls App::stop_composer_turn (core/pidroid-core/src/ui/api/mod.rs, core/pidroid-core/src/ui/app.rs), which stops every running composer submission. A per-conversation Agent::stop_turn(conversation) already exists, and UiLive.busy is already per shown conversation. Gateway.submit also has no conversation id and resolves its target in Rust at submit time, so a send started in one conversation can land in another if the shown conversation changes first.

Wanted: Send/Stop reflect the conversation being looked at. A turn in A leaves B showing Send, and sending in B runs there while A continues. Stop affects only the conversation it is pressed in (a no-op if that conversation is idle), and a send goes to the conversation shown when Send was tapped, never another.

Acceptance: with A running, B shows Send and can send while A continues; Stop in B with B idle does nothing to A; Stop in the running conversation stops only it; switching back to A shows Stop while it runs; a send cannot land in another conversation.


## Notes

**2026-12-24T15:46:39Z**

Design guidance (architecture review, 2026-12-24), one design with pid-pviu, core change first: submit takes a required conversation id from the UI; stopTurn takes one and stops only that conversation's turn and extension runs (Rust has stop_turn(conversation); stop_composer_turn stops every composer turn). A first send creates the conversation, then submits to its id; Send is disabled while a switch is in flight. Send or Stop follows the shown conversation's UiLive.busy plus a per-draft flag between tap and first update. Test switching conversations between tap and submit. The description's pointers are partly stale: stopTurn accepts a conversation id, used only for extension runs.

**2026-12-24T17:17:28Z**

Done: submit and stopTurn name their conversation; App::stop_composer_turn is gone. While a draft's own send runs the button is Stop; a conversation busy otherwise (a run parked on an approval, say) shows Stop beside Send, so it still takes a follow-up. Plan: docs/superpowers/plans/2026-12-24-composer-per-conversation.md.
