import 'dart:async';

// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../gateway/gateway.dart';
import '../host.dart';
import '../host_facts.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import 'settings_page.dart';

/// Settings → Diagnostics: the core's status and error, the last boot time, and the wake
/// plan (foreground service, next alarm), following the status stream; then the build and
/// the phone: the core's `debug_info`, the same facts the bug report's manifest holds
/// (versions, commit, runtime build, schemas, system). Nothing secret or of a conversation.
class DiagnosticsPage extends StatefulWidget {
  const DiagnosticsPage({super.key, required this.gateway, required this.host});

  final Gateway gateway;
  final Host host;

  @override
  State<DiagnosticsPage> createState() => _DiagnosticsPageState();
}

class _DiagnosticsPageState extends State<DiagnosticsPage> {
  UiStatus? _status;
  UiDebugInfo? _info;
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
    _loadInfo();
  }

  Future<void> _loadInfo() async {
    try {
      final facts = await hostFacts(widget.host);
      final info = widget.gateway.debugInfo(
        versionName: facts.versionName,
        versionCode: facts.versionCode,
        platform: facts.platform,
      );
      if (mounted) setState(() => _info = info);
    } catch (_) {
      // The build facts are extra: the status above still shows without them.
    }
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
      if (_info case final i?) ...[
        ('App version', '${i.appVersionName} (${i.appVersionCode})'),
        ('Core version', i.coreVersion),
        ('Commit', i.gitCommit),
        ('Runtime build', i.runtimeBuild),
        if (i.apiStamp.isNotEmpty) ('Runtime packages', i.apiStamp),
        (
          'Schemas',
          'Durable ${i.harnessSchema ?? 'not created yet'}, '
              'policy ${i.policySchema}, surfaces ${i.surfacesSchema}',
        ),
        ('System', i.platform),
        if (i.androidRelease case final r?)
          ('Android', i.androidSdk == null ? r : '$r (API ${i.androidSdk})'),
        if (i.deviceModel case final m?)
          ('Device', [?i.deviceManufacturer, m].join(' ')),
        if (i.buildFingerprint case final b?) ('System build', b),
        ('Core target', i.target),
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
