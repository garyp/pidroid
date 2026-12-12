import 'dart:async';

// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api/types.dart';
import '../trusted/shield.dart';
import 'grants_page.dart';
import 'settings_page.dart';

/// Settings → Device access (design "Android runtime permissions (shared)", P21, P22): one row
/// per device source with an Android runtime permission ([Gateway.deviceAccess], the release
/// declarations). Each row shows the source's title and Android's state, read from [host] when
/// the page opens and each time the app resumes (the user may have changed it in Android's
/// settings). **Turn on** shows the declaration's disclosure first and asks Android only after
/// **Continue**; once Android has denied it twice, the row suggests Android's settings beside **Turn on**,
/// which stays: if Android will not ask, its answer is immediate and nothing is lost.
/// There is no in-app "turn off": an On row offers **Android settings**. The row links to the
/// source's grants (Settings → Permissions at its path) and notes that what the agent reads is
/// kept. Holds the overlay shield ([CardShield]) while open: it turns a permission on.
class DeviceAccessPage extends StatefulWidget {
  const DeviceAccessPage({
    super.key,
    required this.gateway,
    required this.host,
  });

  final Gateway gateway;
  final Host host;

  @override
  State<DeviceAccessPage> createState() => _DeviceAccessPageState();
}

class _DeviceAccessPageState extends State<DeviceAccessPage> {
  List<UiDeviceSource>? _sources;

  /// Android's answer per permission name; absent until read.
  final _granted = <String, bool>{};

  /// Permissions Android will not ask for again (`blocked`), until they read granted.
  final _blocked = <String>{};

  /// Permissions whose request is in flight.
  final _busy = <String>{};
  String? _error;
  late final AppLifecycleListener _lifecycle;

  @override
  void initState() {
    super.initState();
    CardShield.acquire(widget.host);
    _lifecycle = AppLifecycleListener(
      onResume: () => unawaited(_readGranted()),
    );
    _load();
  }

  @override
  void didUpdateWidget(covariant DeviceAccessPage old) {
    super.didUpdateWidget(old);
    if (old.host != widget.host) {
      CardShield.acquire(widget.host);
      CardShield.release(old.host);
    }
  }

  @override
  void dispose() {
    _lifecycle.dispose();
    CardShield.release(widget.host);
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final sources = await widget.gateway.deviceAccess();
      if (!mounted) return;
      setState(() => _sources = sources);
      await _readGranted();
    } catch (e) {
      if (mounted) setState(() => _error = errorText(e));
    }
  }

  /// Reads each source's permission from Android again. A fresh read drops the page's old error line
  /// ([clearError]); the read after a request keeps that request's own error.
  Future<void> _readGranted({bool clearError = true}) async {
    if (clearError && _error != null && mounted) setState(() => _error = null);
    for (final s in _sources ?? const <UiDeviceSource>[]) {
      try {
        final granted = await widget.host.permissionGranted(s.permission);
        if (!mounted) return;
        setState(() {
          _granted[s.permission] = granted;
          if (granted) _blocked.remove(s.permission);
        });
      } on HostError catch (e) {
        if (mounted) setState(() => _error = e.message);
      }
    }
  }

  /// **Turn on**: the declaration's disclosure, then Android's dialog only after **Continue**.
  Future<void> _turnOn(UiDeviceSource s) async {
    final go = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        content: Text(s.disclosure),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(false),
            child: const Text('Cancel'),
          ),
          TextButton(
            onPressed: () => Navigator.of(context).pop(true),
            child: const Text('Continue'),
          ),
        ],
      ),
    );
    if (go != true || !mounted || _busy.contains(s.permission)) return;
    setState(() {
      _busy.add(s.permission);
      _error = null;
    });
    try {
      final answer = await widget.host.requestPermission(s.permission);
      if (!mounted) return;
      setState(() {
        if (answer == 'blocked') _blocked.add(s.permission);
      });
    } on HostError catch (e) {
      if (mounted) setState(() => _error = e.message);
    } finally {
      if (mounted) setState(() => _busy.remove(s.permission));
    }
    await _readGranted(clearError: false);
  }

  Future<void> _openSettings() async {
    try {
      await widget.host.openAppSettings();
    } on HostError catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  @override
  Widget build(BuildContext context) {
    final sources = _sources;
    return SectionScaffold(
      title: 'Device access',
      body: ListView(
        padding: const EdgeInsets.all(16),
        children: [
          if (_error case final error?) ErrorLine(error),
          if (sources != null && sources.isEmpty)
            const Text('No device source needs an Android permission.'),
          for (final s in sources ?? const <UiDeviceSource>[]) _row(s),
        ],
      ),
    );
  }

  Widget _row(UiDeviceSource s) {
    final theme = Theme.of(context);
    final granted = _granted[s.permission];
    final blocked = granted != true && _blocked.contains(s.permission);
    final busy = _busy.contains(s.permission);
    final settings = TextButton(
      onPressed: _openSettings,
      child: const Text('Android settings'),
    );
    return Card(
      key: ValueKey(s.path),
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(s.title, style: theme.textTheme.titleMedium),
            const SizedBox(height: 4),
            if (granted != null)
              Text(
                granted ? 'Android permission: On' : 'Android permission: Off',
              ),
            if (blocked) ...[
              const SizedBox(height: 4),
              Text(
                'Android did not turn this on. If Turn on does nothing, turn on '
                "${s.title} for PiDroid in Android's settings.",
              ),
            ],
            Wrap(
              alignment: WrapAlignment.spaceBetween,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                TextButton(
                  onPressed: () => Navigator.of(context).push(
                    MaterialPageRoute<void>(
                      builder: (_) => GrantsPage(
                        gateway: widget.gateway,
                        host: widget.host,
                        pathPrefix: s.path,
                        title: s.title,
                      ),
                    ),
                  ),
                  child: Text('Permissions for ${s.title}'),
                ),
                if (granted == true)
                  settings
                else if (granted == false) ...[
                  if (blocked) settings,
                  FilledButton(
                    onPressed: busy ? null : () => _turnOn(s),
                    child: const Text('Turn on'),
                  ),
                ],
              ],
            ),
            Text(
              'What the agent reads is kept in the conversation and included in backups.',
              style: theme.textTheme.bodySmall?.copyWith(
                color: theme.colorScheme.onSurfaceVariant,
              ),
            ),
          ],
        ),
      ),
    );
  }
}
