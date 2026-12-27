import 'package:material_ui/material_ui.dart';

import '../src/rust/ui/api/types.dart';
import 'compact_row.dart';
import 'overlay.dart';
import 'tool_view.dart';

/// One entry of a result's `details.calls`: a call the tool made itself (a codemode
/// script's `tools.*` calls, or any tool's that lists them; spec §7.6 "Tool views").
class NestedCall {
  const NestedCall({
    required this.name,
    required this.status,
    this.args,
    this.subject,
    this.error,
    this.taskId,
  });

  final String name;

  /// `pending`, `running`, `sleeping`, `waiting`, `done`, `error` or `cancelled`.
  final String status;

  /// The call's arguments as compact JSON, possibly cut.
  final String? args;

  /// What the call acted on, where its tool says.
  final String? subject;
  final String? error;

  /// The call's task while it is live: an approval of this task waits on this call.
  final String? taskId;
}

const _statuses = {
  'ok': 'done',
  'done': 'done',
  'error': 'error',
  'cancelled': 'cancelled',
  'pending': 'pending',
  'running': 'running',
  'sleeping': 'sleeping',
  'waiting': 'waiting',
};

/// The calls in [detailsJson]'s `calls` list. Empty when there is none, or when any entry
/// has no string `name` or no known `status`: the list is then not the calls contract. An
/// optional field that is not a string is left out.
List<NestedCall> parseNestedCalls(String? detailsJson) {
  final details = decodeOrNull(detailsJson);
  if (details is! Map) return const [];
  final calls = details['calls'];
  if (calls is! List) return const [];
  final out = <NestedCall>[];
  for (final c in calls) {
    if (c is! Map) return const [];
    final name = c['name'];
    final status = _statuses[c['status']];
    if (name is! String || status == null) return const [];
    String? text(String key) => switch (c[key]) {
      final String s => s,
      _ => null,
    };
    out.add(
      NestedCall(
        name: name,
        status: status,
        args: text('args'),
        subject: text('subject'),
        error: text('error'),
        taskId: text('taskId'),
      ),
    );
  }
  return out;
}

/// A nested call as one slim line that looks like a direct call's (`ToolRow`): status icon,
/// name, one-line summary and, unless done or pending, the status in words at the end. The
/// calling row's frame is narrow, so the summary gives way to the name, and the word takes
/// at most [_maxWordShare] of the line. A tap on the line shows the call's arguments, its
/// subject when the arguments were cut, and its error. It draws no frame: it sits in the
/// calling row's.
class NestedCallRow extends StatefulWidget {
  const NestedCallRow({
    super.key,
    required this.call,
    required this.status,
    this.views = const [],
  });

  final NestedCall call;

  /// [NestedCall.status], or `waiting` when the call has a pending approval.
  final String status;

  final List<UiToolView> views;

  @override
  State<NestedCallRow> createState() => _NestedCallRowState();
}

const _maxWordShare = 0.5;

class _NestedCallRowState extends State<NestedCallRow> {
  bool _expanded = false;

  void _toggle() => setState(() => _expanded = !_expanded);

  @override
  Widget build(BuildContext context) {
    final call = widget.call;
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final view = viewFor(widget.views, call.name);
    final args = decodeOrNull(call.args);
    var summary = view != null && args != null
        ? renderSummary(view.summary, args, null)
        : '';
    if (summary.isEmpty) summary = oneLine(call.subject ?? '');
    if (summary.isEmpty) summary = argsSummary(call.args);
    final mono = theme.textTheme.bodySmall?.copyWith(fontFamily: 'monospace');
    final muted = mono?.copyWith(color: scheme.onSurfaceVariant);
    // Arguments that do not parse were cut short: the subject says what was acted on.
    final subject = args == null && call.subject != null
        ? 'subject: ${call.subject}'
        : null;
    final says = CompactStatusWord.says(widget.status);
    return InkWell(
      onTap: _expanded ? null : _toggle,
      excludeFromSemantics: true,
      canRequestFocus: false,
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          CompactStatusIcon(status: widget.status),
          const SizedBox(width: 6),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Semantics(
                  expanded: _expanded,
                  child: InkWell(
                    onTap: _toggle,
                    child: ConstrainedBox(
                      constraints: const BoxConstraints(
                        minHeight: compactRowHeight,
                      ),
                      child: LayoutBuilder(
                        builder: (context, constraints) => Row(
                          children: [
                            Expanded(
                              child: CompactCallHeader(
                                icon: view == null
                                    ? null
                                    : toolViewIcon(view.icon),
                                name: view?.displayName ?? call.name,
                                nameShare: says ? 1 : 0.6,
                                summary: summary,
                                expanded: _expanded,
                              ),
                            ),
                            if (says) ...[
                              const SizedBox(width: 6),
                              ConstrainedBox(
                                constraints: BoxConstraints(
                                  maxWidth:
                                      constraints.maxWidth * _maxWordShare,
                                ),
                                child: CompactStatusWord(
                                  status: widget.status,
                                  maxLines: 1,
                                ),
                              ),
                            ],
                          ],
                        ),
                      ),
                    ),
                  ),
                ),
                if (_expanded) ...[
                  for (final line in [
                    if (view != null && view.displayName != call.name)
                      call.name,
                    ...argsLines(call.args),
                    ?subject,
                  ])
                    SelectableText(line, style: muted),
                  if (call.error case final error?)
                    Padding(
                      padding: const EdgeInsets.only(top: 4),
                      child: SelectableText(
                        error,
                        style: mono?.copyWith(color: scheme.error),
                      ),
                    ),
                  const SizedBox(height: 4),
                ],
              ],
            ),
          ),
        ],
      ),
    );
  }
}
