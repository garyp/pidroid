---
id: pid-n7fh
status: closed
deps: [pid-nwc3]
links: [pid-xc34, pid-xjep]
created: 2026-12-20T16:23:11Z
type: feature
priority: 2
tags: [runtime-js, core, security, owner-observations, release-2-4]
---
# Let the agent search and read past conversations, with approval

Owner request (2026-12-19): the agent should be able to search and read past conversations, gated by an approval card.

Today: the agent only sees the conversation it is in. The conversation list is conversation-meta's session document pushed to the UI (runtime-js/src/builtins/conversation-meta/index.ts); the runtime itself can open any listed conversation and read its entries (harness-adapter.ts conversationFor and Conversation.entries), so the data is reachable, but no tool exposes it and nothing gates reading another conversation's content through an approval.

Wanted: the agent can search past conversations (by phrase in the title and message text, with short excerpts) and read a chosen conversation (paged and capped), with each access behind an approval card that says what will be read. Denying reads nothing. Root and task-owned (subagent) conversations stay out of reach. Results are transcript text, so they are untrusted: plain text, no Markdown or links.

Privacy: past conversations can contain secrets and personal data. The card should make the scope clear (which conversation, or which search and how much of the body), the access should be once/per-use unless the user chooses a standing scope, and consider whether saved secret values should be redacted from what the agent reads (the export path already redacts them).

Open questions: one combined search-and-read tool or two; whether search returns snippets without approval and only full reads need one; a new capability root or approval kind for conversation content versus reusing an existing one; whether the current conversation is exempt; limits per read and per call.

Related: pid-xc34 (searching conversation bodies in the UI) may share a search implementation with this.

Acceptance: the agent can find a past conversation by a phrase in its body and read it; an approval card shows what will be read and denying returns nothing; root and subagent conversations are unreachable; results are capped and shown as untrusted text.

## Notes

**2026-12-27T02:40:38Z**

2026-12-27, permissions lane: build the approval on pid-nwc3 (extension-named permission under a generic root; declarations exported as plain data, pid-jcr9), and merge after it. No /conversations root in Rust. Only the gate enforces it, so the card and docs claim no more. Interface intent until that plan passes architect review.

**2026-12-27T03:37:22Z**

2026-12-27: search and read are built on the branch (no approval yet). Left from code review, to settle before the PR: (1) a skill invocation or an extension-written message is shown as the user's words, including the skill body; (2) reading page N scrubs every earlier message again, one host call each. Also before the PR: the approval on pid-nwc3, a re-review, the emulator acceptance run.

**2026-12-27T14:27:02Z**

Approval built on pid-nwc3 and reviewed; emulator run passed (search and read cards, Allow, Deny, lasting Allow listed in Settings and revoked, paging). Leftovers are pid-xjep.
