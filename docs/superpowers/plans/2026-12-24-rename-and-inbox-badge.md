# Rename from the title and the Inbox badge (pid-mx7t, pid-78vj)

Based on the composer-per-conversation branch (it changes `shell.dart`). UI only: no Rust, bridge or stored change.

## Rename

- `renameConversation(context, gateway, id:, title:)` in `conversation_list_page.dart`: the existing dialog and the
  `setConversationMeta` call with Rust's refusal in a snackbar. The long-press sheet uses it too.
- Chat's app bar title opens it on tap (tooltip "Rename conversation"), and the conversation menu gains **Rename**.
- The new title arrives through `Gateway.conversations()`, which the app bar and drawer already watch.

## Badge

- `inboxWaiting(UiInbox)` in `ui/lib/inbox/inbox_waiting.dart`: approvals, extension, source and skill proposals.
  Notices are not counted (product decision on pid-78vj).
- The shell passes it to the hamburger and the drawer's Inbox row, drawn with Material's `Badge.count` (which caps
  at `999+`).

## Tests

Widget tests first: title tap and menu rename, refusal message, no rename off Chat; badge counts proposals, ignores
notices, is absent for an empty Inbox, on both hamburger and drawer.
