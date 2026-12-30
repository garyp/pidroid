import '../src/rust/ui/api/types.dart';

/// How many Inbox entries wait for an answer: asks and proposals. Notices need none.
int inboxWaiting(UiInbox inbox) =>
    inbox.asks.length + inbox.skills.length + (inbox.source == null ? 0 : 1);
