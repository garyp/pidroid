import '../src/rust/ui/api/types.dart';

/// How many Inbox entries wait for an answer: approvals and proposals. Notices need none.
int inboxWaiting(UiInbox inbox) =>
    inbox.approvals.length +
    inbox.extensions.length +
    inbox.skills.length +
    (inbox.source == null ? 0 : 1);
