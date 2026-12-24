import 'package:material_ui/material_ui.dart';

import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api.dart' show UiError;
import 'settings_page.dart';

/// The plain pre-dialog before a restore (M11): the trusted confirmation is the native
/// restore screen.
const restoreWarning =
    "Restore replaces the parts you choose of PiDroid's data. PiDroid will "
    'close and reopen.';

/// The action that puts back the copy of the conversations PiDroid made before an update
/// changed how they are stored (R3); shown only when such a copy exists.
const restorePreupdateLabel = 'Restore the copy from before the update';

/// The confirmation before [restorePreupdateLabel] runs.
const restorePreupdateWarning =
    'Your conversations go back to how they were saved just before this update; '
    'anything since then is lost. PiDroid converts them again when it opens them, '
    'so this does not undo the update. Settings, permissions and files stay. '
    'PiDroid will restart.';

/// What [restorePreupdateLabel] does, under its section heading (review I2: it helps with
/// conversations damaged after the update; it cannot undo the update, because the same
/// version converts the copy again when it opens it).
const restorePreupdateExplanation =
    'PiDroid saved your conversations just before its last update. Putting them '
    'back helps if they were damaged after the update. It does not undo the update '
    'or go back to an older version: PiDroid converts them again when it opens them.';

/// Settings → Backup. **Export…** opens the system save picker first, and only then asks
/// for the passphrase twice (J3): no passphrase exists while the picker is up. The same
/// dialog asks whether the backup holds the API keys and sign-ins; it does not by default. **Restore…**
/// warns, then picks a file and hands over to the restore screen.
///
/// [resumeTarget] is a save target picked before the process died (the `export:<uri>`
/// route): the page opens on the passphrase prompt for it.
///
/// When PiDroid kept a copy of the conversations from before an update
/// ([Gateway.hasPreupdateCopy]), a third section offers [restorePreupdateLabel], after a
/// confirmation; Rust closes the agent, puts the copy back and starts again.
class BackupPage extends StatefulWidget {
  const BackupPage({
    super.key,
    required this.gateway,
    required this.host,
    this.resumeTarget,
  });

  final Gateway gateway;
  final Host host;
  final String? resumeTarget;

  @override
  State<BackupPage> createState() => _BackupPageState();
}

class _BackupPageState extends State<BackupPage> {
  String? _result;
  String? _error;
  bool _busy = false;

  /// A copy from before an update exists (read once when the page opens).
  bool _preupdateCopy = false;

  @override
  void initState() {
    super.initState();
    _checkPreupdateCopy();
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
    } on UiError catch (e) {
      if (mounted) {
        setState(() {
          _error = e.message;
          _result = null;
        });
      }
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

  Future<void> _checkPreupdateCopy() async {
    bool present;
    try {
      present = await widget.gateway.hasPreupdateCopy();
    } on UiError {
      present = false;
    }
    if (mounted) setState(() => _preupdateCopy = present);
  }

  Future<void> _restorePreupdate() async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('$restorePreupdateLabel?'),
        content: const Text(restorePreupdateWarning),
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
    setState(() => _result = 'Restoring…');
    final status = await widget.gateway.restorePreupdateCopy();
    if (!mounted) return;
    if (status.status == 'failed') {
      // The copy is back, but the restart (which backs it up first) did not finish.
      final why = status.error;
      setState(() {
        _result = null;
        _error =
            'The conversations saved before the update are back, but PiDroid '
            'could not start again${why == null ? '.' : ': $why'}';
      });
      return;
    }
    setState(
      () => _result = 'The conversations saved before the update are back.',
    );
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
    final choice = await showDialog<_ExportChoice>(
      context: context,
      barrierDismissible: false,
      builder: (_) => _PassphraseDialog(targetName: name),
    );
    if (choice == null) {
      // The save picker already created an empty file there.
      await widget.host.discardExportTarget(target);
      return;
    }
    if (!mounted) return;
    setState(() => _result = 'Exporting…');
    final result = await widget.host.exportTo(
      target,
      choice.passphrase,
      choice.includeKeys,
    );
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
            'Replaces the parts of PiDroid\'s data you choose with a backup\'s. '
            'You see what it holds before anything changes.',
          ),
          const SizedBox(height: 8),
          Align(
            alignment: AlignmentDirectional.centerStart,
            child: OutlinedButton(
              onPressed: _busy ? null : () => _run(_restore),
              child: const Text('Restore…'),
            ),
          ),
          if (_preupdateCopy) ...[
            const SizedBox(height: 24),
            Text(
              'Copy from before the update',
              style: theme.textTheme.titleMedium,
            ),
            const SizedBox(height: 4),
            const Text(restorePreupdateExplanation),
            const SizedBox(height: 8),
            Align(
              alignment: AlignmentDirectional.centerStart,
              child: OutlinedButton(
                onPressed: _busy ? null : () => _run(_restorePreupdate),
                child: const Text(restorePreupdateLabel),
              ),
            ),
          ],
          const SizedBox(height: 16),
          if (_result case final result?) Text(result),
          if (_error case final error?) ErrorLine(error),
        ],
      ),
    );
  }
}

typedef _ExportChoice = ({String passphrase, bool includeKeys});

/// Asks for the backup passphrase twice, and whether keys go in; pops both once the
/// passphrases match and are not empty.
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
  bool _includeKeys = false;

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
      Navigator.pop(context, (passphrase: pass, includeKeys: _includeKeys));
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
    scrollable: true,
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
        CheckboxListTile(
          value: _includeKeys,
          onChanged: (v) => setState(() => _includeKeys = v ?? false),
          controlAffinity: ListTileControlAffinity.leading,
          contentPadding: EdgeInsets.zero,
          title: const Text('Include API keys and sign-ins'),
          subtitle: const Text('Anyone who opens the backup can use them.'),
        ),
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
