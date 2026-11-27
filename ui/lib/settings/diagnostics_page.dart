import 'dart:async';

// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../gateway/gateway.dart';
import '../src/rust/ui/api.dart';
import 'settings_page.dart';

/// Settings → Diagnostics: the core's status and error, the last boot time, and the wake
/// plan (foreground service, next alarm), following the status stream.
class DiagnosticsPage extends StatefulWidget {
  const DiagnosticsPage({super.key, required this.gateway});

  final Gateway gateway;

  @override
  State<DiagnosticsPage> createState() => _DiagnosticsPageState();
}

class _DiagnosticsPageState extends State<DiagnosticsPage> {
  UiStatus? _status;
  String? _error;
  StreamSubscription<UiStatus>? _sub;

  @override
  void initState() {
    super.initState();
    try {
      _status = widget.gateway.statusNow();
    } on UiError catch (e) {
      _error = e.message;
    }
    _sub = widget.gateway.status().listen(
      (s) => setState(() {
        _status = s;
        _error = null;
      }),
      onError: (Object e) => setState(() => _error = errorText(e)),
    );
  }

  @override
  void dispose() {
    _sub?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final s = _status;
    final rows = <(String, String)>[
      if (s != null) ...[
        ('Status', s.status),
        if (s.error case final error?) ('Error', error),
        (
          'Last boot',
          s.bootMs == null ? 'Not booted' : '${s.bootMs!.round()} ms',
        ),
        ('Foreground service', s.service ? 'On' : 'Off'),
        ('Next alarm', s.alarmAtMs == null ? 'None' : formatTime(s.alarmAtMs!)),
      ],
    ];
    return SectionScaffold(
      title: 'Diagnostics',
      body: SelectionArea(
        child: ListView(
          padding: const EdgeInsets.all(16),
          children: [
            if (_error case final error?) ErrorLine(error),
            for (final (label, value) in rows)
              Padding(
                padding: const EdgeInsets.symmetric(vertical: 6),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(label, style: Theme.of(context).textTheme.labelMedium),
                    Text(value),
                  ],
                ),
              ),
          ],
        ),
      ),
    );
  }
}
