import 'package:material_ui/material_ui.dart';

import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import 'declared_secret_card.dart';
import 'providers_page.dart';
import 'settings_page.dart';

/// Settings → Secrets (the design's "Settings → Keys", P16): each sealed secret's name, each
/// origin it is sent to (`Sent only to <host>`, with Rust's `net` path for it in monospace) and
/// its header (never its value), with **Remove** after a confirm dialog. The core refuses to remove the
/// provider key (code `provider_key`) and the page shows its text; a provider's row reads
/// `Provider key: <name>`, and tapping it opens Settings → Providers ([ProvidersPage]).
///
/// Above the list is one card per secret a built-in or an extension that is on declares
/// ([DeclaredSecretCard]), with its own **Remove** once a value is saved. The list holds the other saved values,
/// so one can be removed even when nothing declares it any more.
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

  /// Null until [Gateway.declaredSecrets] answers.
  List<UiDeclaredSecret>? _declared;

  @override
  void initState() {
    super.initState();
    _load();
  }

  /// The fields and the list load apart: the list needs a running agent, and a field does not.
  Future<void> _load() async {
    try {
      final declared = await widget.gateway.declaredSecrets();
      if (mounted) setState(() => _declared = declared);
    } on UiError catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
    try {
      final secrets = await widget.gateway.secrets();
      if (mounted) setState(() => _secrets = secrets);
    } on UiError catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  Future<bool> _save(UiDeclaredSecret secret, String value) async {
    setState(() => _error = null);
    var saved = true;
    try {
      await widget.gateway.setDeclaredSecret(
        secret.name,
        value,
        secret.origins,
      );
    } on UiError catch (e) {
      saved = false;
      if (mounted) setState(() => _error = e.message);
    }
    // A refusal too: what is declared may be what changed.
    if (mounted) await _load();
    return saved;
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

  @override
  Widget build(BuildContext context) {
    final declared = _declared ?? const <UiDeclaredSecret>[];
    final fields = {for (final d in declared) d.name};
    final secrets = _secrets?.where((s) => !fields.contains(s.name)).toList();
    return SectionScaffold(
      title: 'Secrets',
      body: ListView(
        padding: const EdgeInsets.all(16),
        children: [
          if (_error case final error?) ErrorLine(error),
          for (final d in declared)
            DeclaredSecretCard(
              key: ValueKey('secret-field-${d.name}'),
              secret: d,
              onSave: (value) => _save(d, value),
              onRemove: _busy || _secrets == null
                  ? null
                  : () => _remove(d.name),
            ),
          if (_secrets?.isEmpty ?? false) const Text('No secrets stored.'),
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
                    // A provider's and an MCP server's key belong to their own settings.
                    if (_declared != null &&
                        s.provider == null &&
                        !s.name.startsWith('mcp-'))
                      const Text('No extension that is on uses this.'),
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
