import 'package:intl/intl.dart';
import 'package:material_ui/material_ui.dart';

import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import '../trusted/shield.dart';
import 'settings_page.dart';

/// Under a version an update left unchecked.
const waitingCheckLine =
    'Waiting to be checked against this update. The original code runs, and '
    'PiDroid checks again the next time it starts.';

/// The row that turns on the original code, with no change of PiDroid's own code.
const originalCodeLabel = 'Original code';

/// Under [originalCodeLabel].
const originalCodeNote = 'PiDroid as it came, without any change you approved.';

/// What the page says while PiDroid waits for a quiet moment and restarts.
const switchingLine =
    'Waiting for PiDroid to finish what it is doing, then restarting it. '
    'This can take a moment.';

/// The dialog's title when a set-aside version is tapped.
const retryTitle = 'Try this version again?';

/// What the dialog says trying again does, after why the version was set aside.
const retryNote =
    'PiDroid restarts its own code on this version. If it does not start, '
    'PiDroid sets it aside again and runs code that does.';

/// Under the version being tried.
const tryingLine = 'Trying again…';

/// Settings → PiDroid's own code: every version of PiDroid's own code that a change you approved
/// made, newest first, and the original code. One tap runs that version: PiDroid waits until
/// nothing is running, then restarts on it (rollback to the original code works the same way).
/// A version PiDroid set aside shows why, and a tap offers to try it again; one an update replaced
/// says what became of it instead. Reads from disk, so it works while the agent is down. Holds the overlay shield
/// ([CardShield]) on [host] while open: a tap changes the code PiDroid runs.
class SourcePage extends StatefulWidget {
  const SourcePage({super.key, required this.gateway, required this.host});

  final Gateway gateway;
  final Host host;

  @override
  State<SourcePage> createState() => _SourcePageState();
}

class _SourcePageState extends State<SourcePage> {
  List<UiJsGeneration>? _generations;
  String? _error;
  bool _busy = false;

  /// The set-aside version being tried again.
  int? _trying;

  @override
  void initState() {
    super.initState();
    CardShield.acquire(widget.host);
    _load();
  }

  @override
  void dispose() {
    CardShield.release(widget.host);
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final list = await widget.gateway.jsGenerations();
      if (mounted) setState(() => _generations = list);
    } on UiError catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  Future<void> _activate(int? id) =>
      _switch(() => widget.gateway.setJsGeneration(id));

  Future<void> _offerRetry(int id, String why) async {
    if (_busy) return;
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text(retryTitle),
        content: SingleChildScrollView(
          child: Text('It was set aside: $why\n\n$retryNote'),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text('Try again'),
          ),
        ],
      ),
    );
    if (ok != true || !mounted) return;
    setState(() => _trying = id);
    await _switch(() => widget.gateway.retryJsGeneration(id));
    if (mounted) setState(() => _trying = null);
  }

  Future<void> _switch(Future<void> Function() run) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await run();
    } on UiError catch (e) {
      if (mounted) setState(() => _error = e.message);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
    await _load();
  }

  @override
  Widget build(BuildContext context) {
    final list = _generations;
    final onOriginal = list != null && !list.any((g) => g.active);
    final when = DateFormat.yMMMd().add_jm();
    return SectionScaffold(
      title: "PiDroid's own code",
      body: ListView(
        padding: const EdgeInsets.all(16),
        children: [
          if (_busy) ...[
            const LinearProgressIndicator(),
            const SizedBox(height: 8),
            const Text(switchingLine),
            const SizedBox(height: 8),
          ],
          if (list != null) ...[
            ListTile(
              key: const ValueKey('original'),
              leading: Icon(
                onOriginal
                    ? Icons.radio_button_checked
                    : Icons.radio_button_off,
              ),
              title: const Text(originalCodeLabel),
              subtitle: const Text(originalCodeNote),
              onTap: _busy || onOriginal ? null : () => _activate(null),
            ),
            if (list.isEmpty)
              const Padding(
                padding: EdgeInsets.symmetric(vertical: 16),
                child: Text('No change to PiDroid has been installed yet.'),
              ),
            for (final g in list)
              ListTile(
                key: ValueKey('generation-${g.id}'),
                leading: Icon(
                  g.active
                      ? Icons.radio_button_checked
                      : Icons.radio_button_off,
                ),
                title: Text(
                  g.description.isEmpty ? 'Change ${g.id}' : g.description,
                ),
                subtitle: Text(
                  [
                    'Version ${g.id}, installed '
                        '${when.format(DateTime.fromMillisecondsSinceEpoch(g.createdMs))}',
                    if (g.active) 'running now',
                    if (g.waiting) waitingCheckLine,
                    if (g.id == _trying)
                      tryingLine
                    else if (g.replaced case final line?)
                      line
                    else if (g.parked case final why?)
                      'Set aside: $why',
                  ].join('\n'),
                ),
                isThreeLine: g.active || g.waiting || g.parked != null,
                enabled: g.replaced == null,
                onTap: _busy || g.active || g.replaced != null
                    ? null
                    : switch (g.parked) {
                        final why? => () => _offerRetry(g.id, why),
                        null => () => _activate(g.id),
                      },
              ),
          ],
          if (_error case final error?) ErrorLine(error),
        ],
      ),
    );
  }
}
