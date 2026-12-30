import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import '../src/rust/ui/api/types.dart';
import 'compact_row.dart';
import 'overlay.dart';
import 'tool_view.dart';

/// One entry of a result's `details.calls`: a call the tool made itself (a codemode
/// script's `tools.*` calls, or any tool's that lists them; spec §7.6 "A tool's own
/// calls").
class NestedCall {
  const NestedCall({
    required this.name,
    required this.status,
    this.args,
    this.argsCut = false,
    this.subject,
    this.error,
    this.taskId,
    this.details,
    this.at,
  });

  final String name;

  /// `pending`, `running`, `sleeping`, `waiting`, `done` (listed as `ok`), `error` or
  /// `cancelled`.
  final String status;

  /// The call's arguments as compact JSON, possibly cut.
  final String? args;

  /// Whether values in [args] were shortened, though it is still JSON.
  final bool argsCut;

  /// What the call acted on, where its tool says.
  final String? subject;
  final String? error;

  /// The call's task while it is live: an approval of this task waits on this call.
  final String? taskId;

  /// What the call's tool reports while it runs: the numbers and short strings that its
  /// view's summary may name.
  final Map<String, Object?>? details;

  /// The call's place among all of its tool's calls, given when some are left out of the
  /// list.
  final int? at;
}

const _statuses = {
  'ok': 'done',
  'error': 'error',
  'cancelled': 'cancelled',
  'pending': 'pending',
  'running': 'running',
  'sleeping': 'sleeping',
  'waiting': 'waiting',
};

/// Each call's place, which keys its row: [NestedCall.at] when every call has one and
/// they strictly increase, else its index in [calls]. The feed's lists do; a tool's own
/// list may give some or repeat them.
List<int> callPlaces(List<NestedCall> calls) {
  var last = -1;
  for (final c in calls) {
    final at = c.at;
    if (at == null || at <= last) {
      return [for (var i = 0; i < calls.length; i++) i];
    }
    last = at;
  }
  return [for (final c in calls) c.at!];
}

/// How many calls [detailsJson]'s `calls` list leaves out (`_omittedCalls`).
int omittedCalls(String? detailsJson) {
  final details = decodeOrNull(detailsJson);
  return switch (details is Map ? details['_omittedCalls'] : null) {
    final int n when n > 0 => n,
    _ => 0,
  };
}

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
        argsCut: c['argsCut'] == true,
        subject: text('subject'),
        error: text('error'),
        taskId: text('taskId'),
        details: switch (c['details']) {
          final Map<String, Object?> details => details,
          _ => null,
        },
        at: switch (c['at']) {
          final int at => at,
          _ => null,
        },
      ),
    );
  }
  return out;
}

/// A nested call as one slim line that looks like a direct call's (`ToolRow`): status icon,
/// name, one-line summary and, unless done, pending or waiting for approval (the calling
/// row and the card say that), the status in words at the end. The
/// calling row's frame is narrow, so the summary gives way to the name, and the word takes
/// at most [_maxWordShare] of the line. A tap on the line shows the call's arguments and
/// its error. Arguments that were shortened, or that do not parse, are labelled
/// "Arguments shortened": a call list's `args` is compact JSON, so text that does not parse
/// is read as JSON that was cut. Where they do not parse, the subject is shown too. It draws no frame: it sits in the
/// calling row's.
class NestedCallRow extends StatefulWidget {
  const NestedCallRow({
    super.key,
    required this.call,
    required this.status,
    this.views = const [],
  });

  final NestedCall call;

  /// [NestedCall.status], or `approval` when the call has a pending approval.
  final String status;

  final List<UiToolView> views;

  @override
  State<NestedCallRow> createState() => _NestedCallRowState();
}

const _maxWordShare = 0.5;

/// Whether [text] is JSON.
bool _parses(String text) {
  try {
    jsonDecode(text);
    return true;
  } on FormatException {
    return false;
  }
}

/// [cut], the start of a JSON text followed by `...`, closed into JSON again: the open
/// string (marked `…`) and brackets are closed, and where that is no JSON (the cut fell in
/// a key, an escape or a literal) what follows the last comma is dropped. Null when nothing
/// can be read.
String? _closeCutJson(String cut) {
  if (!cut.endsWith('...')) return null;
  final text = cut.substring(0, cut.length - 3);
  final open = <String>[];
  var inString = false;
  // The last comma outside a string, and the brackets open there.
  var comma = -1;
  var openAtComma = const <String>[];
  var end = text.length;
  for (var i = 0; i < end; i++) {
    final c = text[i];
    if (inString) {
      if (c == r'\') {
        // An escape the cut fell in is left out.
        final length = i + 1 < end && text[i + 1] == 'u' ? 6 : 2;
        if (i + length > end) {
          end = i;
        } else {
          i += length - 1;
        }
      } else if (c == '"') {
        inString = false;
      }
    } else if (c == '"') {
      inString = true;
    } else if (c == '{' || c == '[') {
      open.add(c == '{' ? '}' : ']');
    } else if ((c == '}' || c == ']') && open.isNotEmpty) {
      open.removeLast();
    } else if (c == ',') {
      comma = i;
      openAtComma = [...open];
    }
  }
  final whole =
      '${text.substring(0, end)}${inString ? '…"' : ''}${open.reversed.join()}';
  if (_parses(whole)) return whole;
  if (comma < 0) return null;
  final head = '${text.substring(0, comma)}${openAtComma.reversed.join()}';
  return _parses(head) ? head : null;
}

class _NestedCallRowState extends State<NestedCallRow>
    with AutomaticKeepAliveClientMixin {
  bool _expanded = false;

  /// What the user opened stays open when its row scrolls far away.
  @override
  bool get wantKeepAlive => _expanded;

  void _toggle() {
    setState(() => _expanded = !_expanded);
    updateKeepAlive();
  }

  @override
  void didUpdateWidget(NestedCallRow old) {
    super.didUpdateWidget(old);
    // Rows are keyed by the call's place: an open one closes when another call takes it.
    // A call's task tells it apart while it is live, else its arguments do.
    final a = old.call;
    final b = widget.call;
    final same =
        a.name == b.name &&
        (a.taskId != null && b.taskId != null
            ? a.taskId == b.taskId
            : a.taskId != b.taskId || a.args == b.args);
    if (!same) {
      _expanded = false;
      updateKeepAlive();
    }
  }

  @override
  Widget build(BuildContext context) {
    super.build(context);
    final call = widget.call;
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final view = viewFor(widget.views, call.name);
    final args = decodeOrNull(call.args);
    var (head: summary, :tail) = view != null && args != null
        ? summaryParts(view.summary, args, call.details)
        : (head: '', tail: '');
    bool none() => summary.isEmpty && tail.isEmpty;
    if (none()) summary = oneLine(call.subject ?? '');
    final parses = call.args == null || _parses(call.args!);
    if (none()) {
      // Cut arguments read like a direct call's where they can be closed again.
      final readable = parses ? call.args : _closeCutJson(call.args!);
      final closed = parses ? null : decodeOrNull(readable);
      if (view != null && closed != null) {
        (head: summary, :tail) = summaryParts(
          view.summary,
          closed,
          call.details,
        );
      }
      if (none()) summary = argsSummary(readable ?? call.args);
    }
    final shortened = call.argsCut || !parses;
    final mono = theme.textTheme.bodySmall?.copyWith(fontFamily: 'monospace');
    final muted = mono?.copyWith(color: scheme.onSurfaceVariant);
    // Arguments that do not parse were cut short: the subject says what was acted on.
    final subject = !parses && call.subject != null
        ? 'subject: ${call.subject}'
        : null;
    // Waiting for approval, the hand and its tooltip say so: a word would crowd out the
    // summary.
    final says =
        widget.status != 'approval' && CompactStatusWord.says(widget.status);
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
                                // Waiting for approval, the name shows whole
                                // even on a narrow screen.
                                nameShare: says
                                    ? 1
                                    : widget.status == 'approval'
                                    ? 0.75
                                    : 0.6,
                                summary: summary,
                                tail: tail,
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
                    if (shortened) 'Arguments shortened',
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
