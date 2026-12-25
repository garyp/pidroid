---
id: pid-cq8t
status: in_progress
deps: [pid-m6u3]
links: [pid-78vj]
created: 2026-12-18T14:54:02Z
type: feature
priority: 1
parent: pid-40lr
tags: [ui, ux, core, owner-observations, daily-reliability]
---
# Show a pending extension proposal inline in its conversation, as well as the Inbox

Owner observation (2026-12-18): "When the agent proposes installing an extension inside of a conversation, currently it only goes to the inbox. It would be nice if it also showed up in the conversation itself so I could approve it right away without having to navigate to the inbox first, but still have it in the inbox if I don't want to deal with it right away so I can come back to it later."

Pending approvals already behave this way: the card shows under its tool-call row in the conversation (ui/lib/conversation/conversation_page.dart) and stays in the Inbox. An extension proposal only appears in the Inbox (ui/lib/trusted/extension_card.dart). Pointers: propose_extension in runtime-js/src/builtins/extension-install/index.ts, the staged proposal in core/pidroid-core/src/ext/proposal.rs, and UiExtensionProposal (core/pidroid-core/src/ui/api/types.rs), which carries no conversation or call anchor.

Wanted: a pending proposal card appears in the conversation where it was proposed, can be answered there, and stays in the Inbox until answered. Answering in either place clears both without a reload; an unanswered proposal is still in the Inbox after a restart. Open question: whether skill and source proposals get the same treatment (they have the same gap with approvals).

Acceptance: the install card appears under the proposing turn in its conversation and in the Inbox; installing or dismissing it in either place clears it in both; an unanswered one survives a restart.


## Notes

**2026-12-24T15:46:39Z**

Product decision (2026-12-24): extension proposals only; skill and source proposals are out of scope. Extension proposals already survive a restart (ext_proposals in policy.db). The dependency on pid-m6u3 is there because it reworks the shared proposal lifecycle and the same schema and Inbox code. This ticket also needs to record the proposing conversation and call.

**2026-12-24T15:50:08Z**

Schema: share one policy.db version bump and one migration from 2.1.0 with pid-m6u3 and pid-lk8i.

**2026-12-24T17:51:32Z**

policy.db 14 adds proposal tables in the SINCE_2_1_0 step (PR 188). Architecture review (2026-12-24): a later schema change before 2.2.0 bumps the version while still extending that one step, so dev databases get the clear Clear storage error.
