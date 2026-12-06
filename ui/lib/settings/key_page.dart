// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../gateway/gateway.dart';
import '../src/rust/ui/api.dart';
import 'settings_page.dart';

/// Settings → Provider key: a password field whose text goes straight to the core on **Save**
/// and is cleared at once; it is never stored or shown here. Shows whether a key is stored.
class KeyPage extends StatefulWidget {
  const KeyPage({super.key, required this.gateway});

  final Gateway gateway;

  @override
  State<KeyPage> createState() => _KeyPageState();
}

class _KeyPageState extends State<KeyPage> {
  final _field = TextEditingController();

  /// Whether the provider's key is among the secrets (Rust names its provider, `UiSecret.provider`);
  /// `null` until known.
  bool? _stored;

  /// PiDroid is not running, so whether a key is stored is not known.
  bool _unknown = false;
  String? _error;
  String? _saved;
  bool _busy = false;

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void dispose() {
    _field.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final secrets = await widget.gateway.secrets();
      if (!mounted) return;
      setState(() {
        _stored = secrets.any((s) => s.provider != null);
        _unknown = false;
      });
    } on UiError catch (e) {
      if (!mounted) return;
      setState(() {
        if (e.code == 'not_running') {
          // Only `missing_key` says no key is stored; otherwise the core cannot tell now.
          _stored = _missingKey() ? false : null;
          _unknown = _stored == null;
        } else {
          _error = e.message;
        }
      });
    }
  }

  bool _missingKey() {
    try {
      return widget.gateway.statusNow().status == 'missing_key';
    } on UiError {
      return false;
    }
  }

  Future<void> _save() async {
    if (_busy) return;
    final key = _field.text;
    _field.clear();
    if (key.isEmpty) return;
    setState(() {
      _busy = true;
      _error = null;
      _saved = null;
    });
    try {
      // Until the Providers page (plan 2g Task 12) replaces this one, the first built-in row.
      final rows = await widget.gateway.providers();
      final row = rows.where((p) => p.kind == 'builtin').firstOrNull;
      if (row == null) {
        throw const UiError(
          code: 'failed',
          message: 'No built-in provider ships',
        );
      }
      await widget.gateway.setProviderKey(row.id, key);
      if (mounted) setState(() => _saved = 'Key saved.');
    } on UiError catch (e) {
      if (mounted) setState(() => _error = e.message);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
    await _load();
  }

  @override
  Widget build(BuildContext context) {
    final stored = _stored;
    return SectionScaffold(
      title: 'Provider key',
      body: ListView(
        padding: const EdgeInsets.all(16),
        children: [
          if (stored != null || _unknown)
            Text(switch (stored) {
              true => 'Key stored',
              false => 'No key stored',
              null => 'Key status unknown (PiDroid is not running)',
            }, style: Theme.of(context).textTheme.titleMedium),
          const SizedBox(height: 8),
          const Text(
            'The key goes straight to PiDroid\'s core, sealed on this device. '
            'It is never shown again. Saving a new key replaces the old one.',
          ),
          const SizedBox(height: 16),
          TextField(
            controller: _field,
            obscureText: true,
            autocorrect: false,
            enableSuggestions: false,
            enableIMEPersonalizedLearning: false,
            keyboardType: TextInputType.visiblePassword,
            decoration: const InputDecoration(
              labelText: 'Provider API key',
              border: OutlineInputBorder(),
            ),
            onSubmitted: (_) => _save(),
          ),
          const SizedBox(height: 12),
          Align(
            alignment: AlignmentDirectional.centerEnd,
            child: FilledButton(
              onPressed: _busy ? null : _save,
              child: const Text('Save'),
            ),
          ),
          if (_saved case final saved?) Text(saved),
          if (_error case final error?) ErrorLine(error),
        ],
      ),
    );
  }
}
