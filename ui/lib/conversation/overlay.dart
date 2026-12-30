import 'dart:convert';

import '../src/rust/ui/api/types.dart';
import 'tool_view.dart' show oneLine, viewFor;

/// One rendered row: a conversation item with its live slot and pending approvals, if any.
/// A row with only a [slot] is a tool call the conversation does not hold yet; a row with
/// only [streaming] is the answer being streamed, with its reasoning so far
/// ([streamingThinking]).
class ChatRow {
  const ChatRow({
    this.item,
    this.slot,
    this.approvals = const [],
    this.reviews = const [],
    this.streaming,
    this.streamingThinking,
    this.askingTasks = const [],
  });

  final UiItem? item;
  final UiSlot? slot;

  /// The pending approvals whose `task_id` is this row's slot's or one of its
  /// `nestedTaskIds` (a codemode script's nested calls), or this extension
  /// run row's task ([UiRunRow.taskId]) under the run's pseudo-tool, in task order; one
  /// task's approvals keep the order they were given in. Both a card declared before the call
  /// ran and one a running call's host call filed carry the call's task id. The slot only
  /// positions the cards; their content is the approvals' own (from `policy.db`).
  final List<UiApproval> approvals;

  /// The waiting reviews proposed by this row's call. The call id, which the runtime
  /// reports, only places the card; its content is Rust's.
  final List<UiReview> reviews;
  final String? streaming;
  final String? streamingThinking;

  /// The tasks, this row's or nested calls', with a question waiting ([asked]).
  final List<String> askingTasks;
}

/// [row], marked as waiting for the user if a tool call in [tasks] (`UiSlots.askingTasks`)
/// is its own or one of its nested calls'.
ChatRow asked(ChatRow row, List<String> tasks) {
  final slot = row.slot;
  if (slot == null || tasks.isEmpty) return row;
  final mine = [
    for (final task in [?slot.taskId, ...slot.nestedTaskIds])
      if (tasks.contains(task)) task,
  ];
  if (mine.isEmpty) return row;
  return ChatRow(
    item: row.item,
    slot: slot,
    approvals: row.approvals,
    reviews: row.reviews,
    askingTasks: mine,
  );
}

/// A tool call's status: `pending`, `running`, `sleeping`, `waiting`, `approval`, `done` or
/// `error`.
String callStatus(ChatRow row) {
  // A call with a card under it, or with a question waiting, waits for the user, though its
  // task reports `sleeping`.
  if (row.approvals.isNotEmpty || row.askingTasks.isNotEmpty) return 'approval';
  final slot = row.slot;
  if (slot != null) return slot.status;
  final tool = row.item?.tool;
  if (tool == null || !tool.done) return 'pending';
  return tool.isError ? 'error' : 'done';
}

/// The tool view of a call's row ([viewFor]), stamped as its slot or its result says.
UiToolView? rowView(ChatRow row, List<UiToolView> views) {
  final slot = row.slot;
  final tool = row.item?.tool;
  final name = tool?.name ?? slot?.name ?? '';
  return slot != null
      ? viewFor(views, name, ext: slot.ext, ver: slot.ver)
      : viewFor(views, name, ext: tool?.ext, ver: tool?.ver);
}

/// Whether [tool] made proposal [p]: a `propose_extension` or `propose_source_change` call with
/// its id, or the `codemode` script whose nested call did (a nested call's id is `<script's call id>/<key>`, pi-durable
/// `harness/tool.ts`).
bool _proposed(UiToolCall tool, UiReview p) => switch (tool.name) {
  'propose_extension' || 'propose_source_change' => p.callId == tool.callId,
  'codemode' => p.callId?.startsWith('${tool.callId}/') ?? false,
  _ => false,
};

/// The rows of [conv] with [live] laid over them: a not-done tool item takes the slot with
/// its call id (the newest item with that id); a slot whose call is not among the items is
/// a row of its own, after the items; pending approvals attach to the row whose slot has
/// their task id as its own or among its nested ones, or to the extension run row
/// ([UiItemKind.run]) of their task when they were filed under its run's pseudo-tool
/// (`run:<ext>/...`); a waiting review proposed in this conversation attaches to
/// the newest item with its call id; the streamed answer is the last row. Approvals and
/// proposals among [asks] that attach nowhere are left to the Inbox.
List<ChatRow> overlay(UiConversation conv, UiLive live, List<UiAsk> asks) {
  final approvals = [for (final ask in asks) ?ask.approval];
  final reviews = [for (final ask in asks) ?ask.review];
  final slots = {for (final s in live.slots) s.callId: s};
  final byTask = <String, List<UiApproval>>{};
  for (final a in approvals) {
    (byTask[a.taskId] ??= []).add(a);
  }
  final used = <String>{};
  final rows = <ChatRow>[];

  // A run row is the runtime's own entry, so its task id is only a claim: it takes the cards
  // of that task filed under the run's pseudo-tool (`run:<ext>/<command>` or
  // `run:<ext>/action`, the broker's record), never a tool call's.
  List<UiApproval> takeRunCards(UiRunRow run) {
    final cards = byTask[run.taskId];
    if (cards == null) return const [];
    final tool = 'run:${run.ext}/${run.command ?? 'action'}';
    final mine = [
      for (final a in cards)
        if (a.tool == tool) a,
    ];
    cards.removeWhere((a) => a.tool == tool);
    return mine;
  }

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
    if (item.run case final run?) {
      rows.add(ChatRow(item: item, approvals: takeRunCards(run)));
      continue;
    }
    rows.add(
      ChatRow(
        item: item,
        slot: slot,
        approvals: attach(slot),
        reviews: [
          if (item.tool case final tool? when newest[tool.callId] == i)
            for (final p in reviews)
              if (p.conversationId == conv.conversationId && _proposed(tool, p))
                p,
        ],
      ),
    );
  }
  for (final s in live.slots) {
    if (used.contains(s.callId)) continue;
    rows.add(ChatRow(slot: s, approvals: attach(s)));
  }
  if (live.streaming case final text?) {
    rows.add(
      ChatRow(streaming: text, streamingThinking: live.streamingThinking),
    );
  }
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

/// One `key: value` line per top-level argument, as upstream `formatToolCallWithArgs`
/// (expanded; pi-coding-agent 1.8.0 `dist/core/tools/render-utils.js`): strings as they are,
/// other values as JSON indented by 2; a non-object is one `args: <json>` line, and text
/// that is not JSON one `args: <text>` line. Empty for `null`, a JSON `null` or `{}`.
List<String> argsLines(String? argsJson) {
  if (argsJson == null) return const [];
  Object? args;
  try {
    args = jsonDecode(argsJson);
  } on FormatException {
    return ['args: $argsJson'];
  }
  if (args == null) return const [];
  const json = JsonEncoder.withIndent('  ');
  String text(Object? v) => v is String ? v : json.convert(v);
  return args is Map<String, dynamic>
      ? [for (final e in args.entries) '${e.key}: ${text(e.value)}']
      : ['args: ${text(args)}'];
}

/// Most characters of one value on the facts line.
const _maxFact = 80;

/// The facts line (Caps and values): the top-level scalars of [detailsJson]'s object, then
/// the scalars of its top-level objects (one level), as `key value` joined by ` · `. Keys
/// are humanized (`contentType` is `content type`); keys starting with `_` (PiDroid's
/// stamp among them) are skipped, and so are the top-level keys in [skip] (those the
/// header's summary already shows). `false`, `null` and `""` are skipped, and so is a
/// `<key>Text` whose value repeats its sibling `<key>`'s (`statusText` "200" next to
/// `status` 200: the same fact twice); equal values under other keys are separate facts
/// (`matches 3 · files 3`). `true` shows the key alone. Each value is on one line, cut to 80 characters.
/// Null when the details hold no such fact.
String? detailsFacts(String? detailsJson, {Set<String> skip = const {}}) {
  if (detailsJson == null) return null;
  Object? details;
  try {
    details = jsonDecode(detailsJson);
  } on FormatException {
    return null;
  }
  if (details is! Map<String, dynamic>) return null;
  final facts = <String>[];
  String asText(Object? v) => oneLine(v is String ? v : jsonEncode(v));
  void add(String key, Object? value, Map<String, dynamic> siblings) {
    if (key.startsWith('_') || value == null || value == false) return;
    final name = key
        .replaceAllMapped(
          RegExp(r'([a-z0-9])([A-Z])'),
          (m) => '${m[1]} ${m[2]}',
        )
        .replaceAll('_', ' ')
        .toLowerCase();
    if (value == true) {
      if (!facts.contains(name)) facts.add(name);
      return;
    }
    var text = asText(value);
    if (text.isEmpty) return;
    if (key.endsWith('Text')) {
      final base = siblings[key.substring(0, key.length - 4)];
      if (base != null && base is! bool && asText(base) == text) return;
    }
    if (text.length > _maxFact) {
      text = text.substring(0, _maxFact - 1);
      final last = text.codeUnitAt(text.length - 1);
      if (last >= 0xD800 && last <= 0xDBFF) {
        text = text.substring(0, text.length - 1);
      }
      text = '$text…';
    }
    facts.add('$name $text');
  }

  bool scalar(Object? v) => v is! Map && v is! List;
  for (final MapEntry(:key, :value) in details.entries) {
    if (scalar(value) && !skip.contains(key)) add(key, value, details);
  }
  for (final MapEntry(key: outer, value: inner) in details.entries) {
    if (outer.startsWith('_') ||
        skip.contains(outer) ||
        inner is! Map<String, dynamic>) {
      continue;
    }
    for (final MapEntry(:key, :value) in inner.entries) {
      if (scalar(value)) add(key, value, inner);
    }
  }
  return facts.isEmpty ? null : facts.join(' · ');
}
