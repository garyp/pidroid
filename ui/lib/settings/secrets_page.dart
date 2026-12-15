// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import 'providers_page.dart';
import 'settings_page.dart';

/// Settings → Secrets (the design's "Settings → Keys", P16): each sealed secret's name, each
/// origin it is sent to (`Sent only to <host>`, with Rust's `net` path for it in monospace) and
/// its header (never its value), with **Remove** after a confirm dialog. The core refuses to remove the
/// provider key (code `provider_key`) and the page shows its text; a provider's row reads
/// `Provider key: <name>`, and tapping it opens Settings → Providers ([ProvidersPage]).
///
/// Above the list is the GitHub token field: write-only (the value is hidden as it is typed, cleared
/// once saved and never read back), sent only to api.github.com and, for git, github.com. A saved token is one row of the
/// list like any other secret, so it is removed the same way.
class SecretsPage extends StatefulWidget {
  const SecretsPage({super.key, required this.gateway, required this.host});

  final Gateway gateway;

  /// Reaches Settings → Providers' sign-in.
  final Host host;

  @override
  State<SecretsPage> createState() => _SecretsPageState();
}

class _SecretsPageState extends State<SecretsPage> {
  List<UiSecret>? _secrets;
  String? _error;

  bool _busy = false;

  final _token = TextEditingController();
  bool _hasToken = false;
  bool _savingToken = false;

  @override
  void initState() {
    super.initState();
    _token.addListener(() => setState(() {}));
    _load();
  }

  @override
  void dispose() {
    _token.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final secrets = await widget.gateway.secrets();
      final has = await widget.gateway.hasGithubToken();
      if (mounted) {
        setState(() {
          _secrets = secrets;
          _hasToken = has;
        });
      }
    } on UiError catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  Future<void> _saveToken() async {
    final token = _token.text.trim();
    if (_savingToken || token.isEmpty) return;
    setState(() {
      _savingToken = true;
      _error = null;
    });
    try {
      await widget.gateway.setGithubToken(token);
      // The value goes at once: nothing on this page keeps it.
      _token.clear();
    } on UiError catch (e) {
      if (mounted) setState(() => _error = e.message);
    } finally {
      if (mounted) setState(() => _savingToken = false);
    }
    await _load();
  }

  Future<void> _remove(String name) async {
    if (_busy) return;
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Remove secret?'),
        content: Text(
          'Tools can no longer use "$name". This cannot be undone.',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text('Remove'),
          ),
        ],
      ),
    );
    if (ok != true || !mounted) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await widget.gateway.removeSecret(name);
    } on UiError catch (e) {
      if (mounted) {
        setState(() {
          _error = e.message;
        });
      }
    } finally {
      if (mounted) setState(() => _busy = false);
    }
    await _load();
  }

  Future<void> _openProviders() async {
    await Navigator.of(context).push(
      MaterialPageRoute<void>(
        builder: (_) =>
            ProvidersPage(gateway: widget.gateway, host: widget.host),
      ),
    );
    if (mounted) await _load();
  }

  /// An origin's `host[:port]` as Rust wrote it (`https://api.example.com` →
  /// `api.example.com`).
  static String _host(String origin) {
    final at = origin.indexOf('://');
    return at < 0 ? origin : origin.substring(at + 3);
  }

  Widget _githubCard(BuildContext context) => Card(
    key: const ValueKey('github-token'),
    child: Padding(
      padding: const EdgeInsets.all(12),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text('GitHub token', style: Theme.of(context).textTheme.titleSmall),
          const SizedBox(height: 4),
          const Text(
            'Fine-grained token: Contents and Pull requests, read and '
            'write, on the repositories you use',
          ),
          const Text('Sent only to api.github.com and github.com (git)'),
          if (_hasToken)
            const Text('A token is saved. Saving another replaces it.'),
          const SizedBox(height: 8),
          TextField(
            controller: _token,
            obscureText: true,
            autocorrect: false,
            enableSuggestions: false,
            enableInteractiveSelection: false,
            decoration: const InputDecoration(
              labelText: 'Token',
              border: OutlineInputBorder(),
            ),
            onSubmitted: (_) => _saveToken(),
          ),
          Align(
            alignment: AlignmentDirectional.centerEnd,
            child: TextButton(
              onPressed: _savingToken || _token.text.trim().isEmpty
                  ? null
                  : _saveToken,
              child: const Text('Save token'),
            ),
          ),
        ],
      ),
    ),
  );

  @override
  Widget build(BuildContext context) {
    final secrets = _secrets;
    return SectionScaffold(
      title: 'Secrets',
      body: ListView(
        padding: const EdgeInsets.all(16),
        children: [
          if (_error case final error?) ErrorLine(error),
          _githubCard(context),
          if (secrets != null && secrets.isEmpty)
            const Text('No secrets stored.'),
          for (final s in secrets ?? const <UiSecret>[])
            Card(
              key: ValueKey(s.name),
              child: Padding(
                padding: const EdgeInsets.all(12),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    if (s.provider case final provider?)
                      // A provider's key is managed in Settings → Providers.
                      InkWell(
                        onTap: _openProviders,
                        child: Text(
                          'Provider key: $provider',
                          style: Theme.of(context).textTheme.titleSmall,
                        ),
                      )
                    else
                      Text(
                        s.name,
                        style: Theme.of(context).textTheme.titleSmall,
                      ),
                    const SizedBox(height: 4),
                    if (s.origins.isEmpty) const Text('Sent to: no origin'),
                    for (final (i, origin) in s.origins.indexed) ...[
                      Text('Sent only to ${_host(origin)}'),
                      if (i < s.originPaths.length &&
                          s.originPaths[i].isNotEmpty)
                        Text(
                          s.originPaths[i],
                          style: Theme.of(context).textTheme.bodySmall
                              ?.copyWith(fontFamily: 'monospace'),
                        ),
                    ],
                    Text('Header: ${s.header}'),
                    Align(
                      alignment: AlignmentDirectional.centerEnd,
                      child: TextButton(
                        onPressed: _busy ? null : () => _remove(s.name),
                        child: const Text('Remove'),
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
