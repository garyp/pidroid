import 'package:intl/intl.dart';
import 'package:material_ui/material_ui.dart';

import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import '../trusted/shield.dart';
import 'settings_page.dart';
import 'version_page.dart';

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

/// Under the version being tried.
const tryingLine = 'Trying again…';

/// Settings → PiDroid's own code: every version of PiDroid's own code that a change you approved
/// made, newest first, and the original code. A tap on a version opens its details
/// ([VersionPage]); a tap on the original code runs it: PiDroid waits until nothing is running,
/// then restarts on it. Reads from disk, so it works while the agent is down. Holds the overlay
/// shield ([CardShield]) on [host] while open: a tap changes the code PiDroid runs.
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

  Future<void> _open(int id) async {
    await Navigator.of(context).push(
      MaterialPageRoute<void>(
        builder: (_) =>
            VersionPage(gateway: widget.gateway, host: widget.host, id: id),
      ),
    );
    await _load();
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
              onTap: _busy || onOriginal
                  ? null
                  : () => _switch(() => widget.gateway.setJsGeneration(null)),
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
                    if (g.replaced case final line?)
                      line
                    else if (g.parked case final why?)
                      'Set aside: $why',
                  ].join('\n'),
                ),
                isThreeLine: g.active || g.waiting || g.parked != null,
                trailing: const Icon(Icons.chevron_right),
                onTap: _busy ? null : () => _open(g.id),
              ),
          ],
          if (_error case final error?) ErrorLine(error),
        ],
      ),
    );
  }
}
