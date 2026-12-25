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

/// Settings → PiDroid's own code: every version of PiDroid's own code that a change you approved
/// made, newest first, and the original code. One tap runs that version: PiDroid waits until
/// nothing is running, then restarts on it (rollback to the original code works the same way).
/// A version PiDroid set aside because it kept PiDroid from starting shows why and cannot be
/// turned on. Reads from disk, so it works while the agent is down. Holds the overlay shield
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

  Future<void> _activate(int? id) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await widget.gateway.setJsGeneration(id);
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
                    if (g.parked case final why?)
                      'Set aside, cannot be turned on: $why',
                  ].join('\n'),
                ),
                isThreeLine: g.active || g.waiting || g.parked != null,
                enabled: g.parked == null,
                onTap: _busy || g.active || g.parked != null
                    ? null
                    : () => _activate(g.id),
              ),
          ],
          if (_error case final error?) ErrorLine(error),
        ],
      ),
    );
  }
}
