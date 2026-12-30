import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../gateway/gateway.dart';
import '../host.dart';
import '../host_facts.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import 'settings_page.dart';

/// Settings → Diagnostics: the core's status and error, the last boot time, and the wake
/// plan (foreground service, next alarm), following the status stream; then the build and
/// the phone: the core's `debug_info`, the same facts the bug report's manifest holds
/// (versions, commit, runtime build, schemas, system, what the package builds needed).
/// Nothing secret or of a conversation.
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
        if (i.trustedProcess case final t?) ..._trustedRows(t),
        for (final b in i.packageBuilds) _buildRow(b),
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

/// The row about one package build that was limited to the free memory.
(String, String) _buildRow(UiPackageBuild b) {
  String mb(int bytes) => '${(bytes / 1000000).toStringAsFixed(1)} MB';
  final outcome = switch (b.outcome) {
    UiBuildOutcome.built => 'Built.',
    UiBuildOutcome.notStarted => 'Not started: too little memory.',
    UiBuildOutcome.ranOut => 'Stopped: it ran out of memory or crashed.',
    UiBuildOutcome.stopped => 'Stopped.',
    UiBuildOutcome.failed => 'Did not build.',
  };
  return (
    'Package build, ${formatTime(b.atMs)}',
    [
      outcome,
      '${mb(b.setBytes)} of packages (${mb(b.inputBytes)} of input).',
      'Expected to need ${mb(b.neededBytes)} of memory; '
          '${mb(b.freeBytes)} was free.',
      if (b.peakBytes case final peak?) 'The build used up to ${mb(peak)}.',
    ].join(' '),
  );
}

/// The rows about the trusted process: how often it and PiDroid's other processes were
/// stopped, and what it costs.
List<(String, String)> _trustedRows(UiTrustedProcess t) {
  String times(int n) => n == 1 ? '1 time' : '$n times';
  String mb(int kb) => '${(kb / 1024).toStringAsFixed(1)} MB';
  String ms(int us) => '${(us / 1000).toStringAsFixed(1)} ms';
  final state = [
    t.running ? 'Running.' : 'Not running.',
    if (t.lastRestartMs case final last?)
      'Restarted ${times(t.restarts)}, last at ${formatTime(last)}.'
    else
      'Never restarted.',
    if (t.spawnFailures > 0) 'Failed to start ${times(t.spawnFailures)}.',
    if (t.unanswered > 0) 'Failed to answer in time ${times(t.unanswered)}.',
  ].join(' ');
  final memory = [
    if ((t.pssKb, t.pssHighestKb) case (final now?, final most?))
      '${mb(now)} now, ${mb(most)} at most.',
    if ((t.privateKb, t.privateHighestKb) case (final now?, final most?))
      'Its own: ${mb(now)} now, ${mb(most)} at most.',
    if ((t.swapPssKb, t.swapPssHighestKb) case (final now?, final most?))
      'Swapped out: ${mb(now)} now, ${mb(most)} at most.',
  ].join(' ');
  final speed = [
    if ((t.startMs, t.startHighestMs) case (final now?, final most?))
      'Started in $now ms (at most $most ms).',
    if ((t.pingUs, t.pingHighestUs, t.bigPingUs, t.bigPingHighestUs) case (
      final small?,
      final smallMost?,
      final big?,
      final bigMost?,
    ))
      'Answers in ${ms(small)} (at most ${ms(smallMost)}), '
          'with 4 KB in ${ms(big)} (at most ${ms(bigMost)}).',
    if ((t.readyAfterReturnMs, t.readyAfterReturnHighestMs) case (
      final now?,
      final most?,
    ))
      'Ready $now ms after you came back (at most $most ms).',
  ].join(' ');
  return [
    ('Trusted process', state),
    if (memory.isNotEmpty) ('Trusted process memory', memory),
    if (speed.isNotEmpty) ('Trusted process speed', speed),
    (
      'Since ${formatTime(t.sinceMs)}',
      'PiDroid started ${times(t.appStarts)}. '
          'Android stopped its other processes ${times(t.otherStops)}. '
          'Its other processes crashed ${times(t.otherCrashes)}.',
    ),
  ];
}
