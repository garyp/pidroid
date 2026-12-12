// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../agent_frame.dart';
import '../gateway/gateway.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import 'fetch_models_sheet.dart';
import 'settings_page.dart';

/// A context window, short, as the custom page's model rows show it: whole thousands with `K`.
/// A multiple of 1024 that is not a multiple of 1000 counts in 1024s (`32768` is `32K`,
/// `131072` is `128K`); anything else in 1000s, rounded (`128000` is `128K`). From 1000K on it
/// is millions with `M`, one decimal, a `.0` dropped (`1000000` is `1M`, `1048576` is `1M`,
/// `1536000` is `1.5M`, `10000000` is `10M`).
String formatContextWindow(int n) {
  final k = n % 1024 == 0 && n % 1000 != 0 ? n ~/ 1024 : (n / 1000).round();
  if (k < 1000) return '${k}K';
  final m = (k / 1000).toStringAsFixed(1);
  return '${m.endsWith('.0') ? m.substring(0, m.length - 2) : m}M';
}

/// A custom provider, added or edited (spec "Custom provider page", Copy): `Name` (read-only
/// once saved), `Base URL`, the `Takes a key` switch, `API key` (a password field, only while
/// `Takes a key` is on; sent only when not empty, so empty keeps the saved key, C18), `On my
/// local network`, then `Models` (each row framed: the names and ids are not PiDroid's) with
/// **Add model** and, once saved, **Fetch models**. **Save** sends everything through
/// [Gateway.saveCustomProvider]; a refusal shows Rust's text under the form and keeps every
/// field. Turning `Takes a key` off on a provider with a key asks first (C18). **Delete
/// provider** asks, deletes and closes the page.
class CustomProviderPage extends StatefulWidget {
  const CustomProviderPage({super.key, required this.gateway, this.provider});

  final Gateway gateway;

  /// The provider edited, as the Providers screen read it; null adds one.
  final UiProvider? provider;

  @override
  State<CustomProviderPage> createState() => _CustomProviderPageState();
}

class _CustomProviderPageState extends State<CustomProviderPage> {
  /// The saved provider as Rust last reported it; null until the first Save.
  late UiProvider? _saved = widget.provider;
  late final _name = TextEditingController(text: widget.provider?.name);
  late final _baseUrl = TextEditingController(text: widget.provider?.baseUrl);
  final _key = TextEditingController();
  late bool _takesKey = widget.provider?.takesKey ?? false;
  late bool _local = widget.provider?.localNetwork ?? false;
  late List<UiCustomModel> _models = [...?widget.provider?.models];
  String? _error;
  bool _busy = false;

  @override
  void dispose() {
    _name.dispose();
    _baseUrl.dispose();
    _key.dispose();
    super.dispose();
  }

  void _tell(String text) =>
      ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(text)));

  /// Reads provider [name]'s row again; returns it, or null when there is none.
  Future<UiProvider?> _row(String name) async {
    final rows = await widget.gateway.providers();
    return rows.where((r) => r.kind == 'custom' && r.name == name).firstOrNull;
  }

  /// Adopts Rust's row as the saved provider (its models replace the list shown).
  void _adopt(UiProvider row) {
    _saved = row;
    _takesKey = row.takesKey;
    _local = row.localNetwork ?? _local;
    _models = [...?row.models];
  }

  /// Whether Rust's [row] holds what [input] submitted: then a `failed` save is C18's (the
  /// config is saved, the key is not). Rust stores the base URL without a trailing `/`.
  static bool _holds(UiProvider row, UiCustomProviderInput input) {
    String url(String u) => u.endsWith('/') ? u.substring(0, u.length - 1) : u;
    final models = row.models ?? const <UiCustomModel>[];
    return row.kind == 'custom' &&
        row.name == input.name &&
        url(row.baseUrl ?? '') == url(input.baseUrl) &&
        row.takesKey == input.takesKey &&
        row.localNetwork == input.localNetwork &&
        models.length == input.models.length &&
        [
          for (var i = 0; i < models.length; i++)
            models[i].id == input.models[i].id &&
                models[i].name == input.models[i].name &&
                models[i].contextWindow == input.models[i].contextWindow &&
                models[i].images == input.models[i].images,
        ].every((same) => same);
  }

  Future<void> _save() async {
    if (_busy) return;
    final saved = _saved;
    if (saved != null && saved.hasKey && !_takesKey) {
      final ok = await _confirm(
        'Stop sending a key to ${saved.name}? The saved key is deleted.',
        'Delete key',
      );
      if (!mounted) return;
      if (ok != true) {
        setState(() => _takesKey = true);
        return;
      }
    }
    final name = saved?.name ?? _name.text;
    final key = _takesKey && _key.text.isNotEmpty ? _key.text : null;
    final input = UiCustomProviderInput(
      original: saved?.name,
      name: name,
      baseUrl: _baseUrl.text,
      takesKey: _takesKey,
      localNetwork: _local,
      models: List.of(_models),
    );
    setState(() {
      _busy = true;
      _error = null;
    });
    Object? failure;
    try {
      await widget.gateway.saveCustomProvider(input, key: key);
    } catch (e) {
      failure = e;
    }
    if (failure == null) {
      // Saved: the page now edits Rust's row.
      if (mounted) _tell('Provider saved.');
      _key.clear();
      UiProvider? row;
      try {
        row = await _row(name);
      } catch (e) {
        failure = e;
      }
      if (!mounted) return;
      setState(() {
        _busy = false;
        if (row != null) _adopt(row);
        if (failure != null) _error = errorText(failure);
      });
      return;
    }
    // Refused or failed: every field keeps its value. `failed` is also C18's "saved, but the
    // key could not be stored"; only when Rust's row now holds exactly what was submitted is
    // the provider saved, and then the page only learns that (Name fixed, Fetch and Delete).
    UiProvider? row;
    if (failure is UiError && failure.code == 'failed') {
      try {
        final now = await _row(name);
        if (now != null && _holds(now, input)) row = now;
      } catch (_) {
        // The save's own error is the one shown.
      }
    }
    if (!mounted) return;
    setState(() {
      _busy = false;
      if (row != null) {
        _saved = row;
        _key.clear();
      }
      _error = errorText(failure!);
    });
  }

  Future<void> _delete() async {
    final saved = _saved;
    if (_busy || saved == null) return;
    final ok = await _confirm(
      'Delete ${saved.name}? Its key and models are removed. Conversations '
          'that use it will ask you to choose another model.',
      'Delete',
    );
    if (ok != true || !mounted) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await widget.gateway.deleteCustomProvider(saved.name);
    } catch (e) {
      if (mounted) {
        setState(() {
          _busy = false;
          _error = errorText(e);
        });
      }
      return;
    }
    if (!mounted) return;
    _tell('Provider deleted.');
    Navigator.of(context).pop();
  }

  Future<void> _fetch() async {
    final saved = _saved;
    if (_busy || saved == null) return;
    final added = await showFetchModelsSheet(
      context,
      widget.gateway,
      saved.name,
    );
    if (added == null || !mounted) return;
    try {
      final row = await _row(saved.name);
      if (!mounted || row == null) return;
      // Merge: the ids Rust has now that it did not have before are appended; model edits
      // not saved yet stay as they are.
      final before = {for (final m in saved.models ?? const []) m.id};
      final shown = {for (final m in _models) m.id};
      setState(() {
        _models = [
          ..._models,
          for (final m in row.models ?? const <UiCustomModel>[])
            if (!before.contains(m.id) && !shown.contains(m.id)) m,
        ];
        _saved = row;
      });
    } catch (e) {
      if (mounted) setState(() => _error = errorText(e));
    }
  }

  Future<void> _addModel() async {
    final model = await showDialog<UiCustomModel>(
      context: context,
      builder: (_) => const _ModelForm(),
    );
    if (model != null && mounted) setState(() => _models = [..._models, model]);
  }

  Future<bool?> _confirm(String text, String yes) => showDialog<bool>(
    context: context,
    builder: (context) => AlertDialog(
      content: Text(text),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context, false),
          child: const Text('Cancel'),
        ),
        FilledButton(
          onPressed: () => Navigator.pop(context, true),
          child: Text(yes),
        ),
      ],
    ),
  );

  Widget _modelRow(UiCustomModel m) {
    final name = m.name;
    final line = [
      m.id,
      if (m.images) 'images',
      if (m.contextWindow case final n?) formatContextWindow(n),
    ].join(' · ');
    return Padding(
      key: ObjectKey(m),
      padding: const EdgeInsets.only(bottom: 8),
      child: Row(
        children: [
          Expanded(
            child: AgentContentFrame(
              capped: false,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  if (name != null && name.isNotEmpty) Text(name),
                  Text(line, style: Theme.of(context).textTheme.bodySmall),
                ],
              ),
            ),
          ),
          IconButton(
            icon: const Icon(Icons.close),
            onPressed: _busy
                ? null
                : () => setState(
                    () => _models = [
                      for (final o in _models)
                        if (!identical(o, m)) o,
                    ],
                  ),
          ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final saved = _saved;
    return SectionScaffold(
      title: saved?.name ?? 'Add custom provider',
      body: ListView(
        padding: const EdgeInsets.all(16),
        children: [
          TextField(
            controller: _name,
            readOnly: saved != null,
            autocorrect: false,
            enableSuggestions: false,
            decoration: const InputDecoration(
              labelText: 'Name',
              helperText: 'Letters, digits, - and _. Cannot be changed later.',
              helperMaxLines: 2,
            ),
          ),
          const SizedBox(height: 8),
          TextField(
            controller: _baseUrl,
            autocorrect: false,
            enableSuggestions: false,
            keyboardType: TextInputType.url,
            decoration: const InputDecoration(
              labelText: 'Base URL',
              helperText:
                  'An OpenAI-compatible API, up to the part before '
                  '/chat/completions. Example: http://192.168.1.20:11434/v1',
              helperMaxLines: 3,
            ),
          ),
          SwitchListTile(
            contentPadding: EdgeInsets.zero,
            title: const Text('Takes a key'),
            value: _takesKey,
            onChanged: _busy ? null : (v) => setState(() => _takesKey = v),
          ),
          if (_takesKey)
            TextField(
              controller: _key,
              obscureText: true,
              autocorrect: false,
              enableSuggestions: false,
              enableIMEPersonalizedLearning: false,
              keyboardType: TextInputType.visiblePassword,
              decoration: const InputDecoration(
                labelText: 'API key',
                helperText:
                    'Sent only to this provider, as Authorization: Bearer. '
                    'Leave empty to keep the saved key.',
                helperMaxLines: 3,
              ),
            ),
          SwitchListTile(
            contentPadding: EdgeInsets.zero,
            title: const Text('On my local network'),
            subtitle: const Text(
              'Lets PiDroid reach this URL on a private or local address.',
            ),
            value: _local,
            onChanged: _busy ? null : (v) => setState(() => _local = v),
          ),
          const SizedBox(height: 8),
          Row(
            children: [
              Expanded(
                child: Text(
                  'Models',
                  style: Theme.of(context).textTheme.titleSmall
                      ?.copyWith(color: Theme.of(context).colorScheme.primary),
                ),
              ),
              if (saved != null)
                TextButton(
                  onPressed: _busy ? null : _fetch,
                  child: const Text('Fetch models'),
                ),
              TextButton(
                onPressed: _busy ? null : _addModel,
                child: const Text('Add model'),
              ),
            ],
          ),
          if (_models.isEmpty)
            const Padding(
              padding: EdgeInsets.symmetric(vertical: 8),
              child: Text(
                'No models yet. Add a model id or fetch the list from the server.',
              ),
            ),
          for (final m in _models) _modelRow(m),
          if (_error case final error?) ErrorLine(error),
          const SizedBox(height: 8),
          Wrap(
            alignment: WrapAlignment.spaceBetween,
            spacing: 8,
            children: [
              FilledButton(
                onPressed: _busy ? null : _save,
                child: const Text('Save'),
              ),
              if (saved != null)
                OutlinedButton(
                  onPressed: _busy ? null : _delete,
                  child: const Text('Delete provider'),
                ),
            ],
          ),
        ],
      ),
    );
  }
}

/// The model form (Copy "Model form"): `Model id`, `Display name (optional)`, `Context window
/// (optional)` (digits only; Rust checks the range), `Accepts images`. Pops the model, or null.
/// Rust checks every field at Save.
class _ModelForm extends StatefulWidget {
  const _ModelForm();

  @override
  State<_ModelForm> createState() => _ModelFormState();
}

class _ModelFormState extends State<_ModelForm> {
  final _id = TextEditingController();
  final _name = TextEditingController();
  final _context = TextEditingController();
  bool _images = false;

  @override
  void dispose() {
    _id.dispose();
    _name.dispose();
    _context.dispose();
    super.dispose();
  }

  void _add() {
    final name = _name.text;
    Navigator.pop(
      context,
      UiCustomModel(
        id: _id.text,
        name: name.isEmpty ? null : name,
        contextWindow: int.tryParse(_context.text),
        images: _images,
      ),
    );
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    content: SingleChildScrollView(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          TextField(
            controller: _id,
            autofocus: true,
            autocorrect: false,
            enableSuggestions: false,
            onChanged: (_) => setState(() {}),
            decoration: const InputDecoration(labelText: 'Model id'),
          ),
          TextField(
            controller: _name,
            decoration: const InputDecoration(
              labelText: 'Display name (optional)',
            ),
          ),
          TextField(
            controller: _context,
            keyboardType: TextInputType.number,
            // Up to 9 digits: past Rust's 10,000,000 cap, so Rust words the refusal.
            inputFormatters: [
              FilteringTextInputFormatter.digitsOnly,
              LengthLimitingTextInputFormatter(9),
            ],
            decoration: const InputDecoration(
              labelText: 'Context window (optional)',
            ),
          ),
          SwitchListTile(
            contentPadding: EdgeInsets.zero,
            title: const Text('Accepts images'),
            value: _images,
            onChanged: (v) => setState(() => _images = v),
          ),
        ],
      ),
    ),
    actions: [
      TextButton(
        onPressed: () => Navigator.pop(context),
        child: const Text('Cancel'),
      ),
      FilledButton(
        onPressed: _id.text.isEmpty ? null : _add,
        child: const Text('Add'),
      ),
    ],
  );
}
