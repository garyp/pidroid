/// Which of the conversation's rows are steps, and how consecutive steps fold into one run.
///
/// A step is what the assistant does between two pieces of content: thinking, or a tool call
/// with nothing for the user in it. Content is never folded: prompts, replies, extension run
/// rows, `render_ui` surfaces (a script's included), a call whose view draws components, a
/// call whose details say `_keepVisible: true` and a call with an extension proposal card.
library;

import '../src/rust/ui/api/types.dart';
import 'inline_surface.dart';
import 'nested_calls.dart';
import 'overlay.dart';
import 'tool_view.dart' show decodeOrNull;

/// A part of the feed, in order.
sealed class FeedPart {
  const FeedPart();
}

/// A row of content, shown as it is.
class RowEntry extends FeedPart {
  const RowEntry(this.row);
  final ChatRow row;
}

/// The surfaces a `codemode` script drew, apart from the script's row.
class DrawnEntry extends FeedPart {
  const DrawnEntry(this.row);

  /// The script's row.
  final ChatRow row;
}

/// Consecutive steps: one or more.
class StepGroup extends FeedPart {
  const StepGroup({
    required this.key,
    required this.steps,
    this.inProgress = false,
  });

  /// The key of the part before the group (`start` if none), so it is stable while the group
  /// grows.
  final String key;
  final List<ChatRow> steps;

  /// The run is busy and nothing follows the group yet.
  final bool inProgress;

  /// The step that waits for the user, if any.
  ChatRow? get waiting {
    for (final s in steps.reversed) {
      if (s.approvals.isNotEmpty) return s;
    }
    return null;
  }

  /// The last unfinished step, else the last.
  ChatRow get current => steps.lastWhere(
    (s) => !_finished.contains(stepStatus(s)),
    orElse: () => steps.last,
  );

  /// Whether some step has not finished.
  bool get unfinished => steps.any((s) => !_finished.contains(stepStatus(s)));

  /// Whether any step is among the [open] ones ([rowKey]s). A group is open by its steps,
  /// not by [key], so it stays open as steps arrive on either side of it.
  bool isOpen(Set<String> open) =>
      steps.any((s) => _stepKeys(s).any(open.contains));

  /// How many steps failed.
  int get failed => steps.where(stepFailed).length;

  /// The steps that show while the group is folded: the failed, those with cards and those
  /// that say part of them is not shown.
  List<ChatRow> get visibleFolded => [
    for (final s in steps)
      if (s.approvals.isNotEmpty || stepFailed(s) || _cut(s)) s,
  ];
}

const _finished = {'done', 'error', 'cancelled'};

/// What tells [row] apart from the other rows of the feed.
String rowKey(ChatRow row) {
  if (row.item case final item?) return item.key;
  if (row.slot case final slot?) return 'slot:${slot.callId}';
  return row.streaming!.isEmpty && row.streamingThinking != null
      ? streamedThinkingKey
      : 'streaming';
}

/// The [rowKey] of the thinking of the answer being streamed.
const streamedThinkingKey = 'streaming-thinking';

/// The keys [row] may have been opened under: its own, and, for a call the conversation
/// holds, the one it had while it was only a live slot.
List<String> _stepKeys(ChatRow row) => [
  rowKey(row),
  if (row.item?.tool case final tool?) 'slot:${tool.callId}',
];

bool _cut(ChatRow row) =>
    (row.slot?.truncatedBytes ?? row.item?.truncatedBytes ?? 0) > 0;

/// Whether the call's details ask for its row to stay in view, as any tool's may
/// (runtime-js/agent-docs/docs/extension-ui.md "Keeping a call in view").
bool _keepVisible(ChatRow row) {
  final json = row.slot != null
      ? row.slot!.detailsJson
      : row.item?.tool?.detailsJson;
  // Details can be large: only those that name the flag are decoded.
  if (json == null || !json.contains('_keepVisible')) return false;
  final details = decodeOrNull(json);
  return details is Map && details['_keepVisible'] == true;
}

/// A step's status, as [callStatus] has it; thinking runs while it streams.
String stepStatus(ChatRow row) {
  if (row.streaming != null) return 'running';
  if (row.item?.kind == UiItemKind.thinking) return 'done';
  return callStatus(row);
}

/// A failed call, or a script some of whose calls failed.
bool stepFailed(ChatRow row) {
  if (stepStatus(row) == 'error') return true;
  final details = row.slot != null
      ? row.slot!.detailsJson
      : row.item?.tool?.detailsJson;
  return parseNestedCalls(details).any((c) => c.status == 'error');
}

bool _isStep(ChatRow row, List<UiToolView> views) {
  final item = row.item;
  if (item != null && item.kind == UiItemKind.thinking) return true;
  if (item != null && item.kind != UiItemKind.tool) return false;
  if (row.extensions.isNotEmpty || _keepVisible(row)) return false;
  if (item != null && row.slot == null && renderUiCall(item) != null) {
    return false;
  }
  return rowView(row, views)?.componentsJson == null;
}

/// The feed of [rows] ([overlay]) with its steps grouped. [views] are the tool views, and
/// [busy] says a run is under way.
List<FeedPart> groupSteps(
  List<ChatRow> rows, {
  required List<UiToolView> views,
  required bool busy,
}) {
  final parts = <FeedPart>[];
  var steps = <ChatRow>[];
  var before = 'start';

  void flush({bool last = false}) {
    if (steps.isEmpty) return;
    parts.add(StepGroup(key: before, steps: steps, inProgress: last && busy));
    before = rowKey(steps.last);
    steps = [];
  }

  void content(FeedPart part, String key) {
    flush();
    parts.add(part);
    before = key;
  }

  for (var row in rows) {
    if (row.streaming case final text?) {
      if (row.streamingThinking case final thinking?) {
        steps.add(ChatRow(streaming: '', streamingThinking: thinking));
        if (text.isEmpty) continue;
        row = ChatRow(streaming: text);
      } else if (text.isEmpty && steps.isNotEmpty) {
        // No text yet, as while a tool call's arguments arrive: the run goes on.
        continue;
      }
      content(RowEntry(row), rowKey(row));
      continue;
    }
    final item = row.item;
    if (_isStep(row, views)) {
      steps.add(row);
    } else {
      content(RowEntry(row), rowKey(row));
    }
    // A script's `tools.render_ui` surfaces follow its row, outside any run of steps.
    if (item != null && row.slot == null && codemodeRenders(item) != null) {
      content(DrawnEntry(row), 'drawn:${item.key}');
    }
  }
  flush(last: true);
  return parts;
}
