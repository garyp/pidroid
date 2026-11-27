import 'dart:convert';

// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../gateway/gateway.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import 'settings_page.dart';

/// Settings → Activity: the newest 200 audit rows (time, kind, a one-line detail). The detail
/// carries runtime-influenced values (tool names, paths): plain text only. Tapping a row
/// shows its whole detail.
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

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    try {
      final rows = await widget.gateway.activity(limit: 200);
      if (mounted) {
        setState(() {
          _rows = rows;
          _error = null;
        });
      }
    } on UiError catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  @override
  Widget build(BuildContext context) {
    final rows = _rows;
    return SectionScaffold(
      title: 'Activity',
      actions: [
        IconButton(
          tooltip: 'Refresh',
          icon: const Icon(Icons.refresh),
          onPressed: _load,
        ),
      ],
      body: ListView(
        children: [
          if (_error case final error?)
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 16),
              child: ErrorLine(error),
            ),
          if (rows != null && rows.isEmpty)
            const ListTile(title: Text('No activity yet.')),
          for (final r in rows ?? const <UiAudit>[])
            ListTile(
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
            ),
        ],
      ),
    );
  }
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
