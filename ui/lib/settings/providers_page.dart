// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../gateway/gateway.dart';
import '../src/rust/ui/api/types.dart';
import 'custom_provider_page.dart';
import 'settings_page.dart';

/// `1 model` or `<n> models` (Copy: model counts).
String modelsText(int n) => n == 1 ? '1 model' : '$n models';

/// Settings → Providers (spec C21, Copy): section `Built-in`, the built-in rows in
/// [Gateway.providers] order (name, trailing status), then section `Custom` (name, subtitle
/// `<n> models · <status>`, `1 model` for one). Every text is Rust's: names from the table or as the user saved
/// them, statuses as `UiProvider.statusText` words them (Dart never words a status). A built-in
/// row opens its [BuiltinProviderPage], a custom row its [CustomProviderPage], and **Add custom
/// provider** an empty [CustomProviderPage]; the list reloads when the page closes.
class ProvidersPage extends StatefulWidget {
  const ProvidersPage({super.key, required this.gateway});

  final Gateway gateway;

  @override
  State<ProvidersPage> createState() => _ProvidersPageState();
}

class _ProvidersPageState extends State<ProvidersPage> {
  List<UiProvider>? _rows;
  String? _error;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    try {
      final rows = await widget.gateway.providers();
      if (mounted) {
        setState(() {
          _rows = rows;
          _error = null;
        });
      }
    } catch (e) {
      if (mounted) setState(() => _error = errorText(e));
    }
  }

  /// Opens [page], then reads the list again.
  Future<void> _open(Widget page) async {
    await Navigator.of(context)
        .push(MaterialPageRoute<void>(builder: (_) => page));
    if (mounted) await _load();
  }

  @override
  Widget build(BuildContext context) {
    final rows = _rows ?? const <UiProvider>[];
    return SectionScaffold(
      title: 'Providers',
      body: ListView(
        children: [
          if (_error case final error?)
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 16),
              child: ErrorLine(error),
            ),
          const _SectionHeader('Built-in'),
          for (final p in rows.where((p) => p.kind == 'builtin'))
            ListTile(
              key: ValueKey(p.id),
              title: Text(p.name),
              trailing: Text(p.statusText),
              onTap: () => _open(
                BuiltinProviderPage(gateway: widget.gateway, provider: p),
              ),
            ),
          const _SectionHeader('Custom'),
          for (final p in rows.where((p) => p.kind == 'custom'))
            ListTile(
              key: ValueKey(p.id),
              title: Text(p.name),
              subtitle: Text('${modelsText(p.modelCount)} · ${p.statusText}'),
              onTap: () => _open(
                CustomProviderPage(gateway: widget.gateway, provider: p),
              ),
            ),
          Padding(
            padding: const EdgeInsets.all(16),
            child: Align(
              alignment: AlignmentDirectional.centerStart,
              child: FilledButton.tonalIcon(
                icon: const Icon(Icons.add),
                label: const Text('Add custom provider'),
                onPressed: () =>
                    _open(CustomProviderPage(gateway: widget.gateway)),
              ),
            ),
          ),
        ],
      ),
    );
  }
}

/// A built-in provider (Copy, "Built-in page"): title `<name>` with its status, then section
/// `Sign in` with one row per method (2g: `API key`, C20). The API key method holds a password
/// field whose text goes straight to the core on **Save key** and is cleared at once (never
/// stored or shown here), the helper `Sent only to <origin host>. <key help>`, and **Remove
/// key** (only with a key stored) after a confirm dialog. Then the line
/// `<n> models in PiDroid's built-in list`. After each action the page reads its row again.
class BuiltinProviderPage extends StatefulWidget {
  const BuiltinProviderPage({
    super.key,
    required this.gateway,
    required this.provider,
  });

  final Gateway gateway;

  /// The row as the Providers screen read it; the page keeps its own copy current.
  final UiProvider provider;

  @override
  State<BuiltinProviderPage> createState() => _BuiltinProviderPageState();
}

class _BuiltinProviderPageState extends State<BuiltinProviderPage> {
  final _field = TextEditingController();
  late UiProvider _p = widget.provider;
  String? _error;
  bool _busy = false;

  @override
  void dispose() {
    _field.dispose();
    super.dispose();
  }

  void _tell(String text) =>
      ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(text)));

  /// Reads this provider's row again.
  Future<void> _reload() async {
    try {
      final rows = await widget.gateway.providers();
      final row = rows.where((r) => r.id == _p.id).firstOrNull;
      if (mounted && row != null) setState(() => _p = row);
    } catch (e) {
      if (mounted) setState(() => _error = errorText(e));
    }
  }

  /// Runs [action] (busy, errors shown on the page), then [done]'s snackbar and a reload.
  Future<void> _run(Future<void> Function() action, String done) async {
    setState(() {
      _busy = true;
      _error = null;
    });
    var ok = false;
    try {
      await action();
      ok = true;
    } catch (e) {
      if (mounted) setState(() => _error = errorText(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
    if (!mounted) return;
    if (ok) _tell(done);
    await _reload();
  }

  Future<void> _save() async {
    if (_busy) return;
    final key = _field.text;
    _field.clear();
    if (key.isEmpty) return;
    await _run(() => widget.gateway.setProviderKey(_p.id, key), 'Key saved.');
  }

  Future<void> _remove() async {
    if (_busy) return;
    final name = _p.name;
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        content: Text(
          'Remove the $name key? Conversations that use $name will ask you '
          'to choose another model.',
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
    await _run(
      () => widget.gateway.removeProviderCredential(_p.id),
      'Key removed.',
    );
  }

  Widget _apiKey(UiAuthMethod method) {
    final help = _p.keyHelp;
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          TextField(
            controller: _field,
            obscureText: true,
            autocorrect: false,
            enableSuggestions: false,
            enableIMEPersonalizedLearning: false,
            keyboardType: TextInputType.visiblePassword,
            decoration: InputDecoration(
              labelText: method.label,
              helperText: help == null
                  ? 'Sent only to ${_p.originHost}.'
                  : 'Sent only to ${_p.originHost}. $help',
              helperMaxLines: 3,
              border: const OutlineInputBorder(),
            ),
            onSubmitted: (_) => _save(),
          ),
          const SizedBox(height: 12),
          Wrap(
            alignment: WrapAlignment.end,
            spacing: 8,
            children: [
              if (_p.hasKey)
                OutlinedButton(
                  onPressed: _busy ? null : _remove,
                  child: const Text('Remove key'),
                ),
              FilledButton(
                onPressed: _busy ? null : _save,
                child: const Text('Save key'),
              ),
            ],
          ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    return SectionScaffold(
      title: _p.name,
      actions: [
        Center(
          child: Padding(
            padding: const EdgeInsetsDirectional.only(end: 16),
            child: Text(_p.statusText),
          ),
        ),
      ],
      body: ListView(
        padding: const EdgeInsets.only(bottom: 16),
        children: [
          const _SectionHeader('Sign in'),
          for (final m in _p.methods) ...[
            ListTile(title: Text(m.label)),
            if (m.kind == UiAuthKind.apiKey) _apiKey(m),
          ],
          if (_error case final error?)
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 16),
              child: ErrorLine(error),
            ),
          const SizedBox(height: 16),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 16),
            child: Text(
              "${modelsText(_p.modelCount)} in PiDroid's built-in list",
            ),
          ),
        ],
      ),
    );
  }
}

/// A section's title line.
class _SectionHeader extends StatelessWidget {
  const _SectionHeader(this.text);

  final String text;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.fromLTRB(16, 16, 16, 8),
    child: Text(
      text,
      style: Theme.of(context).textTheme.titleSmall
          ?.copyWith(color: Theme.of(context).colorScheme.primary),
    ),
  );
}
