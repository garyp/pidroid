import 'dart:convert';

import '../src/rust/ui/api/types.dart';
import 'tool_view.dart' show oneLine;

/// One rendered row: a conversation item with its live slot and pending approvals, if any.
/// A row with only a [slot] is a tool call the conversation does not hold yet; a row with
/// only [streaming] is the answer being streamed.
class ChatRow {
  const ChatRow({
    this.item,
    this.slot,
    this.approvals = const [],
    this.streaming,
  });

  final UiItem? item;
  final UiSlot? slot;

  /// The pending approvals whose `task_id` is this row's slot's or one of its
  /// `nestedTaskIds` (a codemode script's nested calls: plan 2c Task 8), in task order; one
  /// task's approvals keep the order they were given in. Both a card declared before the call
  /// ran and one a running call's host call filed carry the call's task id. The slot only
  /// positions the cards; their content is the approvals' own (from `policy.db`).
  final List<UiApproval> approvals;
  final String? streaming;
}

/// The rows of [conv] with [live] laid over them: a not-done tool item takes the slot with
/// its call id (the newest item with that id); a slot whose call is not among the items is
/// a row of its own, after the items; pending approvals attach to the row whose slot has
/// their task id as its own or among its nested ones; the streamed answer is the last row.
/// Approvals that attach nowhere are left to the Inbox.
List<ChatRow> overlay(
  UiConversation conv,
  UiLive live,
  List<UiApproval> approvals,
) {
  final slots = {for (final s in live.slots) s.callId: s};
  final byTask = <String, List<UiApproval>>{};
  for (final a in approvals) {
    (byTask[a.taskId] ??= []).add(a);
  }
  final used = <String>{};
  final rows = <ChatRow>[];

  List<UiApproval> attach(UiSlot? slot) {
    if (slot == null) return const [];
    return [
      for (final task in [?slot.taskId, ...slot.nestedTaskIds])
        ...?byTask.remove(task),
    ];
  }

  // Call ids can repeat across turns: a slot belongs to the newest item with its call id.
  final newest = {
    for (final (i, item) in conv.items.indexed)
      if (item.tool case final tool?) tool.callId: i,
  };
  for (final (i, item) in conv.items.indexed) {
    UiSlot? slot;
    if (item.tool case final tool? when newest[tool.callId] == i) {
      final s = slots[tool.callId];
      if (s != null) {
        used.add(tool.callId);
        // A done item is final; a slot left over from its run is stale.
        if (!tool.done) slot = s;
      }
    }
    rows.add(ChatRow(item: item, slot: slot, approvals: attach(slot)));
  }
  for (final s in live.slots) {
    if (used.contains(s.callId)) continue;
    rows.add(ChatRow(slot: s, approvals: attach(s)));
  }
  if (live.streaming case final text?) rows.add(ChatRow(streaming: text));
  return rows;
}

/// One line, at most 120 characters: the `key: value` pairs of [argsJson]'s top-level
/// object (strings as they are, other values as JSON), or the JSON itself when it is not an
/// object. Empty for `null`.
String argsSummary(String? argsJson) {
  if (argsJson == null) return '';
  String text;
  try {
    final v = jsonDecode(argsJson);
    text = v is Map<String, dynamic>
        ? v.entries
              .map(
                (e) =>
                    '${e.key}: ${e.value is String ? e.value : jsonEncode(e.value)}',
              )
              .join(', ')
        : argsJson;
  } on FormatException {
    text = argsJson;
  }
  return oneLine(text);
}
