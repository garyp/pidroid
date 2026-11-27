// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../host.dart';
import 'settings_page.dart';

/// The plain pre-dialog before a restore (M11): the trusted confirmation is the native
/// restore screen.
const restoreWarning =
    "Restore replaces all of PiDroid's data. PiDroid will close and reopen.";

/// Settings → Backup. **Export…** opens the system save picker first, and only then asks
/// for the passphrase twice (J3): no passphrase exists while the picker is up. **Restore…**
/// warns, then picks a file and hands over to the native restore screen.
///
/// [resumeTarget] is a save target picked before the process died (the `export:<uri>`
/// route): the page opens on the passphrase prompt for it.
class BackupPage extends StatefulWidget {
  const BackupPage({super.key, required this.host, this.resumeTarget});

  final Host host;
  final String? resumeTarget;

  @override
  State<BackupPage> createState() => _BackupPageState();
}

class _BackupPageState extends State<BackupPage> {
  String? _result;
  String? _error;
  bool _busy = false;

  @override
  void initState() {
    super.initState();
    if (widget.resumeTarget case final target?) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _run(() => _exportTo(target));
      });
    }
  }

  Future<void> _run(Future<void> Function() call) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
      _result = null;
    });
    try {
      await call();
    } on HostError catch (e) {
      if (mounted && !e.cancelled) {
        setState(() {
          _error = e.message;
          _result = null;
        });
      }
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _export() async {
    final target = await widget.host.pickExportTarget();
    if (target == null || !mounted) return;
    await _exportTo(target);
  }

  Future<void> _exportTo(String target) async {
    String? name;
    try {
      name = await widget.host.exportTargetName(target);
    } on HostError {
      name = null;
    }
    if (!mounted) return;
    final pass = await showDialog<String>(
      context: context,
      barrierDismissible: false,
      builder: (_) => _PassphraseDialog(targetName: name),
    );
    if (pass == null) {
      // The save picker already created an empty file there.
      await widget.host.discardExportTarget(target);
      return;
    }
    if (!mounted) return;
    setState(() => _result = 'Exporting…');
    final result = await widget.host.exportTo(target, pass);
    if (mounted) setState(() => _result = result);
  }

  Future<void> _restore() async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Restore a backup?'),
        content: const Text(restoreWarning),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text('Restore'),
          ),
        ],
      ),
    );
    if (ok != true || !mounted) return;
    await widget.host.restoreBackup();
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return SectionScaffold(
      title: 'Backup',
      body: ListView(
        padding: const EdgeInsets.all(16),
        children: [
          Text('Export', style: theme.textTheme.titleMedium),
          const SizedBox(height: 4),
          const Text(
            'Saves all of PiDroid\'s data, encrypted with a passphrase you choose. '
            'Keep the passphrase: the backup cannot be opened without it.',
          ),
          const SizedBox(height: 8),
          Align(
            alignment: AlignmentDirectional.centerStart,
            child: FilledButton(
              onPressed: _busy ? null : () => _run(_export),
              child: const Text('Export…'),
            ),
          ),
          const SizedBox(height: 24),
          Text('Restore', style: theme.textTheme.titleMedium),
          const SizedBox(height: 4),
          const Text(
            'Replaces all of PiDroid\'s data with a backup. You check what it '
            'contains before anything changes.',
          ),
          const SizedBox(height: 8),
          Align(
            alignment: AlignmentDirectional.centerStart,
            child: OutlinedButton(
              onPressed: _busy ? null : () => _run(_restore),
              child: const Text('Restore…'),
            ),
          ),
          const SizedBox(height: 16),
          if (_result case final result?) Text(result),
          if (_error case final error?) ErrorLine(error),
        ],
      ),
    );
  }
}

/// Asks for the backup passphrase twice; pops it when both match and are not empty.
class _PassphraseDialog extends StatefulWidget {
  const _PassphraseDialog({required this.targetName});

  /// The save target's display name (the file the user just chose), when known.
  final String? targetName;

  @override
  State<_PassphraseDialog> createState() => _PassphraseDialogState();
}

class _PassphraseDialogState extends State<_PassphraseDialog> {
  final _first = TextEditingController();
  final _second = TextEditingController();
  String? _error;

  @override
  void dispose() {
    _first.dispose();
    _second.dispose();
    super.dispose();
  }

  void _submit() {
    final pass = _first.text;
    if (pass.isEmpty) {
      setState(() => _error = 'Enter a passphrase.');
    } else if (pass != _second.text) {
      setState(() => _error = 'The passphrases differ.');
    } else {
      Navigator.pop(context, pass);
    }
  }

  Widget _field(TextEditingController c, String label) => TextField(
    controller: c,
    obscureText: true,
    autocorrect: false,
    enableSuggestions: false,
    enableIMEPersonalizedLearning: false,
    keyboardType: TextInputType.visiblePassword,
    decoration: InputDecoration(labelText: label),
  );

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: const Text('Backup passphrase'),
    content: Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text(
          widget.targetName == null
              ? 'Save to the file you chose'
              : 'Save to: ${widget.targetName}',
        ),
        const SizedBox(height: 8),
        _field(_first, 'Passphrase'),
        const SizedBox(height: 8),
        _field(_second, 'Repeat passphrase'),
        if (_error case final error?) ErrorLine(error),
      ],
    ),
    actions: [
      TextButton(
        onPressed: () => Navigator.pop(context),
        child: const Text('Cancel'),
      ),
      FilledButton(onPressed: _submit, child: const Text('Export')),
    ],
  );
}
