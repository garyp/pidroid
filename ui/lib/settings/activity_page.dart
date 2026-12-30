import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import '../gateway/gateway.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import 'settings_page.dart';

/// The rows [ActivityPage] reads at a time.
const activityPageRows = 200;

/// Settings → Activity: the audit rows (time, kind, a one-line detail), newest first, read a
/// page at a time as the list is scrolled to its end. The detail carries runtime-influenced
/// values (tool names, paths): plain text only. Tapping a row shows its whole detail.
class ActivityPage extends StatefulWidget {
  const ActivityPage({super.key, required this.gateway});

  final Gateway gateway;

  @override
  State<ActivityPage> createState() => _ActivityPageState();
}

class _ActivityPageState extends State<ActivityPage> {
  List<UiAudit>? _rows;
  String? _error;
  final _expanded = <int>{};

  /// Whether rows older than the last one may be left.
  bool _more = false;
  bool _loading = false;

  /// Counts reloads from the newest row, so a page read before one is dropped.
  int _generation = 0;

  @override
  void initState() {
    super.initState();
    _load();
  }

  /// Reads the newest page, or with [older] the page after the rows shown.
  Future<void> _load({bool older = false}) async {
    if (older && _loading) return;
    final generation = older ? _generation : ++_generation;
    _loading = true;
    try {
      final page = await widget.gateway.activity(
        before: older ? _rows!.last.id : null,
        limit: activityPageRows,
      );
      if (!mounted || generation != _generation) return;
      setState(() {
        _rows = [if (older) ...?_rows, ...page];
        _more = page.length == activityPageRows;
        _error = null;
      });
    } on UiError catch (e) {
      if (mounted && generation == _generation) {
        // No further page is asked for until Refresh.
        setState(() {
          _error = e.message;
          _more = false;
        });
      }
    } finally {
      if (generation == _generation) _loading = false;
    }
  }

  @override
  Widget build(BuildContext context) {
    final rows = _rows ?? const <UiAudit>[];
    final head = <Widget>[
      if (_error case final error?)
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: 16),
          child: ErrorLine(error),
        ),
      if (_rows != null && rows.isEmpty)
        const ListTile(title: Text('No activity yet.')),
    ];
    return SectionScaffold(
      title: 'Activity',
      actions: [
        IconButton(
          tooltip: 'Refresh',
          icon: const Icon(Icons.refresh),
          onPressed: _load,
        ),
      ],
      body: ListView.builder(
        itemCount: head.length + rows.length + (_more ? 1 : 0),
        itemBuilder: (context, i) {
          if (i < head.length) return head[i];
          final at = i - head.length;
          if (at < rows.length) return _row(rows[at]);
          // The end of what is read is built: the next page.
          _load(older: true);
          return const Padding(
            padding: EdgeInsets.all(16),
            child: Center(child: CircularProgressIndicator()),
          );
        },
      ),
    );
  }

  Widget _row(UiAudit r) => ListTile(
    key: ValueKey(r.id),
    title: Text(r.kind),
    subtitle: Text(
      '${formatTime(r.atMs)}\n${detailLine(r.detailJson)}',
      maxLines: _expanded.contains(r.id) ? null : 2,
      overflow: _expanded.contains(r.id)
          ? TextOverflow.visible
          : TextOverflow.ellipsis,
    ),
    onTap: () => setState(() {
      if (!_expanded.remove(r.id)) _expanded.add(r.id);
    }),
  );
}

/// An audit detail object as one line: `key: value, …` (non-string values as JSON). Text
/// that is not a JSON object is shown as it is, on one line.
String detailLine(String json) {
  Object? decoded;
  try {
    decoded = jsonDecode(json);
  } on FormatException {
    decoded = null;
  }
  final String line;
  if (decoded is Map<String, Object?>) {
    line = [
      for (final MapEntry(:key, :value) in decoded.entries)
        '$key: ${value is String ? value : jsonEncode(value)}',
    ].join(', ');
  } else {
    line = json;
  }
  return line.replaceAll(RegExp(r'\s+'), ' ');
}
