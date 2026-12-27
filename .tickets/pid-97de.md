---
id: pid-97de
status: in_progress
deps: []
links: [pid-wweb]
created: 2026-12-23T16:14:17Z
type: feature
priority: 2
tags: [ui, core, runtime-js, ux, release-2-5]
---
# Send while a reply runs; Stop returns waiting messages to the composer

pi-durable 1.11's Conversation.abort() returns the queued inputs it withdrew; Stop could put them back in the composer. Split from pid-i7k7; owner asked for it 2026-12-23.


## Notes

**2026-12-23T16:15:12Z**

2026-12-23: the composer shows only Stop while its own send runs, so a typed message is queued only when sent during a turn the composer did not start (scheduled, extension or surface turn). Design with the owner before building.

**2026-12-23T16:20:21Z**

2026-12-23: the owner prefers letting the user queue messages: Send stays during a reply, the queued message shows as waiting, and Stop returns it to the composer. Bigger feature; skipped for now, to be done with pid-wweb (Stop is global).

**2026-12-27T02:38:15Z**

2026-12-27: planned for 2.5.0 (epic pid-brni), because the ticket asks for a design with the owner first.

**2026-12-27T19:42:03Z**

Product requirements (product manager, 2026-12-27). Owner's preference, 2026-12-23: Send stays during a reply, the queued message shows as waiting, and Stop returns it to the composer. Build after pid-wqqs merges; a short design first (architect: where a waiting message is kept, persisted before it is shown, and what Stop returns). Check Pi Durable's current queue and abort API first.

1. While a reply runs, the composer keeps Send beside Stop. The user can type and send as usual, attachments included.
2. A message sent during a run does not interrupt it. It appears at the end of the conversation at once as the user's bubble, marked as waiting in a quiet way (owner decision 37), and is delivered when the current turn ends. Several can wait; they are delivered in the order sent.
3. Stop ends the run and returns every waiting message of this conversation to the composer, in order, with their attachments, and sends none of them. Text already in the composer is kept, after the returned text. Nothing the user typed is ever lost by pressing Stop.
4. A waiting message can be taken back on its own: one action on the bubble returns it to the composer.
5. Waiting messages survive leaving the conversation, an app restart and an update; they are never shown as sent before they are stored.
6. The same holds for turns the composer did not start (scheduled runs, extension or surface turns).
7. While an approval card or one of the assistant's questions is waiting, behaviour is unchanged: the card or question is answered first.
8. Slash commands are not queued in this version: say so in the composer if one is tried during a run, or run it as today if that is what happens now. The implementer says which.
9. If delivery fails, the message stays visible as not sent, with a way to retry or take it back.

Acceptance, on an emulator: a message sent during a reply shown waiting and then delivered; two waiting messages delivered in order; Stop returning them to the composer with existing draft text kept; one waiting message taken back; a waiting message surviving a restart; one sent during a scheduled run. With the implementer's own choices.
