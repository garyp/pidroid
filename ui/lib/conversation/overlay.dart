import 'dart:convert';

import '../src/rust/ui/api/types.dart';

/// One rendered row: a conversation item with its live slot and pending approval, if any.
/// A row with only a [slot] is a tool call the conversation does not hold yet; a row with
/// only [streaming] is the answer being streamed.
class ChatRow {
  const ChatRow({this.item, this.slot, this.approval, this.streaming});

  final UiItem? item;
  final UiSlot? slot;

  /// The pending approval whose `task_id` is this row's slot's. The slot only positions the
  /// card; its content is the approval's own (from `policy.db`).
  final UiApproval? approval;
  final String? streaming;
}

/// The rows of [conv] with [live] laid over them: a not-done tool item takes the slot with
/// its call id; a slot whose call is not among the items is a row of its own, after the
/// items; a pending approval attaches to the row whose slot has its task id; the streamed
/// answer is the last row. Approvals that attach nowhere are left to the Inbox.
List<ChatRow> overlay(
  UiConversation conv,
  UiLive live,
  List<UiApproval> approvals,
) {
  final slots = {for (final s in live.slots) s.callId: s};
  final byTask = <String, UiApproval>{};
  for (final a in approvals) {
    byTask.putIfAbsent(a.taskId, () => a);
  }
  final used = <String>{};
  final rows = <ChatRow>[];

  UiApproval? attach(UiSlot? slot) {
    final task = slot?.taskId;
    return task == null ? null : byTask.remove(task);
  }

  for (final item in conv.items) {
    UiSlot? slot;
    if (item.tool case final tool?) {
      final s = slots[tool.callId];
      if (s != null) {
        used.add(tool.callId);
        // A done item is final; a slot left over from its run is stale.
        if (!tool.done) slot = s;
      }
    }
    rows.add(ChatRow(item: item, slot: slot, approval: attach(slot)));
  }
  for (final s in live.slots) {
    if (used.contains(s.callId)) continue;
    rows.add(ChatRow(slot: s, approval: attach(s)));
  }
  if (live.streaming case final text?) rows.add(ChatRow(streaming: text));
  return rows;
}

/// Most characters [argsSummary] returns.
const _maxSummary = 120;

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
  text = text.replaceAll(RegExp(r'\s+'), ' ').trim();
  if (text.length <= _maxSummary) return text;
  var cut = text.substring(0, _maxSummary - 1);
  // Never split a surrogate pair.
  final last = cut.codeUnitAt(cut.length - 1);
  if (last >= 0xD800 && last <= 0xDBFF) cut = cut.substring(0, cut.length - 1);
  return '$cut…';
}
