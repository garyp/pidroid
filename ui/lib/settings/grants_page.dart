// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import '../trusted/shield.dart';
import 'settings_page.dart';

/// Settings → Permissions: each grant in force (Rust's sentence, its verb and path, and Rust's
/// status line) with **Revoke**. Paths can be agent-chosen: plain text only. Holds the overlay
/// shield ([CardShield]) on [host] while open (Decision 15, amended).
class GrantsPage extends StatefulWidget {
  const GrantsPage({super.key, required this.gateway, required this.host});

  final Gateway gateway;
  final Host host;

  @override
  State<GrantsPage> createState() => _GrantsPageState();
}

class _GrantsPageState extends State<GrantsPage> {
  List<UiGrant>? _grants;
  String? _error;
  final _busy = <int>{};

  @override
  void initState() {
    super.initState();
    CardShield.acquire(widget.host);
    _load();
  }

  @override
  void didUpdateWidget(covariant GrantsPage old) {
    super.didUpdateWidget(old);
    if (old.host != widget.host) {
      CardShield.acquire(widget.host);
      CardShield.release(old.host);
    }
  }

  @override
  void dispose() {
    CardShield.release(widget.host);
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final grants = await widget.gateway.grants();
      if (mounted) {
        setState(() {
          _grants = grants;
          _error = null;
        });
      }
    } on UiError catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  Future<void> _revoke(int id) async {
    if (!_busy.add(id)) return;
    setState(() {});
    try {
      await widget.gateway.revokeGrant(id);
    } on UiError catch (e) {
      if (mounted) setState(() => _error = e.message);
    } finally {
      _busy.remove(id);
    }
    await _load();
  }

  @override
  Widget build(BuildContext context) {
    final grants = _grants;
    final theme = Theme.of(context);
    return SectionScaffold(
      title: 'Permissions',
      body: ListView(
        padding: const EdgeInsets.all(16),
        children: [
          if (_error case final error?) ErrorLine(error),
          if (grants != null && grants.isEmpty)
            const Text('No permissions granted.'),
          for (final g in grants ?? const <UiGrant>[])
            Card(
              key: ValueKey(g.id),
              child: Padding(
                padding: const EdgeInsets.all(12),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    // Rust's sentence, the grant itself in monospace, then Rust's status line.
                    Text(g.sentence),
                    const SizedBox(height: 4),
                    Text(
                      '${g.verb} ${g.path}',
                      style: theme.textTheme.bodySmall?.copyWith(
                        fontFamily: 'monospace',
                      ),
                    ),
                    const SizedBox(height: 4),
                    Text(g.status),
                    // Rust's line naming the saved keys this grant lets requests use (C22).
                    if (g.keysNote case final note?)
                      Text(note, key: ValueKey('keys-note-${g.id}')),
                    Align(
                      alignment: AlignmentDirectional.centerEnd,
                      child: TextButton(
                        onPressed: _busy.contains(g.id)
                            ? null
                            : () => _revoke(g.id),
                        child: const Text('Revoke'),
                      ),
                    ),
                  ],
                ),
              ),
            ),
        ],
      ),
    );
  }
}
