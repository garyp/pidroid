# Approval cards name their conversation

Ticket pid-j5rv. Approved by the owner 2026-12-23.

## Intent

A card in the Inbox does not say which conversation asked, so the user answers without context. It should name the
conversation and open it.

## Design

- The card shows a row at its top: the conversation's title and an arrow. Tapping it opens that conversation.
- Where: Inbox cards, which is where notifications lead. Not cards shown inside their own conversation, nor the
  link dialog, whose request belongs to no conversation.
- The conversation is the thread the approval is filed under, so a subagent's request names the main conversation.
- The title is untrusted text (the agent can influence it): one line, plain, under a "From conversation" label in
  the agent content frame.
- An approval with no conversation, or one that is not listed, has no row.

## Approaches

1. Rust puts the thread id on `UiApproval`; Dart takes the title from the conversation list it already streams.
   A rename shows at once. **Picked:** the smaller change, with one source for titles.
2. Rust puts the title on `UiApproval` as well. Rust would have to join the runtime's conversation list into the
   approval view and refresh cards on a rename.

## Constraints

- No stored format changes: `approvals.thread` is already written.

## Non-goals

- Scrolling to the tool call inside the conversation (the pending card is already at its end).
- Timestamps on cards (pid-w41x).

## Left to the builder

The row's exact styling and the Dart plumbing.
