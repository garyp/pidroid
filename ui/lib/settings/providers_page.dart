import 'dart:async';

// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../agent_frame.dart';
import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api/types.dart';
import 'custom_provider_page.dart';
import 'settings_page.dart';
import 'sign_in_sheet.dart';

/// `1 model` or `<n> models` (Copy: model counts).
String modelsText(int n) => n == 1 ? '1 model' : '$n models';

/// Settings → Providers (spec C21, Copy): section `Built-in`, the built-in rows in
/// [Gateway.providers] order (name, trailing status), then section `Custom` (name, subtitle
/// `<n> models · <status>`, `1 model` for one). Every text is Rust's: names from the table or as the user saved
/// them, statuses as `UiProvider.statusText` words them (Dart never words a status). A built-in
/// row opens its [BuiltinProviderPage], a custom row its [CustomProviderPage], and **Add custom
/// provider** an empty [CustomProviderPage]; the list reloads when the page closes. A provider an
/// extension declares has its own section, `From extensions` (shown while there is one): the
/// name and `From extension <ext>` come from the extension, so each is drawn in an
/// [AgentContentFrame]; the subtitle `<n> models · <status>` is Rust's. It opens the same page as
/// a built-in.
class ProvidersPage extends StatefulWidget {
  const ProvidersPage({super.key, required this.gateway, required this.host});

  final Gateway gateway;

  /// Opens the browser for a sign-in (2h).
  final Host host;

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
                BuiltinProviderPage(
                  gateway: widget.gateway,
                  host: widget.host,
                  provider: p,
                ),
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
          if (rows.any((p) => p.kind == 'extension')) ...[
            const _SectionHeader('From extensions'),
            for (final p in rows.where((p) => p.kind == 'extension'))
              ListTile(
                key: ValueKey(p.id),
                title: AgentContentFrame(capped: false, child: Text(p.name)),
                subtitle: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    AgentContentFrame(
                      capped: false,
                      child: Text('From extension ${p.extensionName}'),
                    ),
                    Text('${modelsText(p.modelCount)} · ${p.statusText}'),
                  ],
                ),
                onTap: () => _open(
                  BuiltinProviderPage(
                    gateway: widget.gateway,
                    host: widget.host,
                    provider: p,
                  ),
                ),
              ),
          ],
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
/// `Sign in` with one row per method, in Rust's order (C20). An OAuth row is a tile with the
/// method's label and helper; tapping it signs in (the replace dialog first when another method
/// is stored), through the waiting sheet ([showSignInSheet]). While it is the stored method, the
/// tile shows the status and **Sign out** (after a confirm dialog). The API key method holds a
/// password field whose text goes straight to the core on **Save key** and is cleared at once
/// (never stored or shown here), the helper `Sent only to <origin host>. <key help>`, and
/// **Remove key** (only while the key is the stored method) after a confirm dialog; saving a key
/// over a sign-in asks first. Under the key field, the budget line (Rust's `UiBudget.budgetLine`;
/// Decision 26, preflight G11): what the saved daily limits stop, and that they are no limit in
/// money. When a key or a sign-in is saved while no provider had a credential (the first
/// credential), its snackbar carries that line too. Then the line
/// `<n> models in PiDroid's built-in list`. After each action the page reads its row again.
///
/// An extension's provider (`kind` `extension`) shows the same page. Its name, the line
/// `From extension <ext>` and its key hint come from the extension and sit in
/// [AgentContentFrame]s. It has only the API key method (none for a provider that takes no
/// key), and the models line reads `<n> models from the extension`.
class BuiltinProviderPage extends StatefulWidget {
  const BuiltinProviderPage({
    super.key,
    required this.gateway,
    required this.host,
    required this.provider,
  });

  final Gateway gateway;
  final Host host;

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

  /// The budget line; `null` until read, or when it cannot be (PiDroid not running).
  String? _budgetLine;

  @override
  void initState() {
    super.initState();
    _readBudgetLine();
  }

  Future<void> _readBudgetLine() async {
    try {
      final line = (await widget.gateway.budget()).budgetLine;
      if (mounted) setState(() => _budgetLine = line);
    } catch (_) {
      // No line while the budget cannot be read; the page works without it.
    }
  }

  /// Whether no provider has a credential yet: a save now is the first (the snackbar then
  /// carries the budget line). `false` when the list cannot be read.
  Future<bool> _noCredentialYet() async {
    try {
      return !(await widget.gateway.providers()).any((p) => p.hasKey);
    } catch (_) {
      return false;
    }
  }

  @override
  void dispose() {
    _field.dispose();
    super.dispose();
  }

  /// A snackbar of [text]; with [budgetLine], the budget line under it, shown longer.
  void _tell(String text, {bool budgetLine = false}) {
    final line = budgetLine ? _budgetLine : null;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        duration: Duration(seconds: line == null ? 4 : 8),
        content: line == null
            ? Text(text)
            : Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [Text(text), const SizedBox(height: 4), Text(line)],
              ),
      ),
    );
  }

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

  /// Runs [action] (busy, errors shown on the page), then [done]'s snackbar (with the budget
  /// line when [first]) and a reload.
  Future<void> _run(
    Future<void> Function() action,
    String done, {
    bool first = false,
  }) async {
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
    if (ok) {
      if (first) await _readBudgetLine();
      if (!mounted) return;
      _tell(done, budgetLine: first);
    }
    await _reload();
  }

  Future<void> _save() async {
    if (_busy) return;
    final key = _field.text;
    _field.clear();
    if (key.isEmpty) return;
    final active = _p.activeMethod;
    if (active != null && active != 'api_key' && !await _replace('sign-in')) {
      return;
    }
    if (!mounted) return;
    final first = await _noCredentialYet();
    if (!mounted) return;
    await _run(
      () => widget.gateway.setProviderKey(_p.id, key),
      'Key saved.',
      first: first,
    );
  }

  Future<void> _remove() async {
    if (_busy) return;
    final name = _p.name;
    // An extension's name is its own text: the dialog's wording does not use it.
    final fromExtension = _p.kind == 'extension';
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        content: Text(
          fromExtension
              ? "Remove this provider's key? Conversations that use it will "
                    'ask you to choose another model.'
              : 'Remove the $name key? Conversations that use $name will ask '
                    'you to choose another model.',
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

  /// Asks whether to replace the stored credential ([what]: `key` or `sign-in`) (Copy).
  Future<bool> _replace(String what) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        content: Text(
          'Replace the saved ${_p.name} $what with this one? '
          'The old one is deleted when sign-in succeeds.',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text('Continue'),
          ),
        ],
      ),
    );
    return ok == true && mounted;
  }

  /// Signs in with OAuth method [m]: the replace dialog when another method is stored, then
  /// the core's sign-in, the browser and the waiting sheet.
  Future<void> _signIn(UiAuthMethod m) async {
    if (_busy) return;
    final active = _p.activeMethod;
    if (active != null && active != m.id) {
      if (!await _replace(active == 'api_key' ? 'key' : 'sign-in')) return;
    }
    final first = await _noCredentialYet();
    if (!mounted) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    UiSignInState? result;
    try {
      final UiSignIn s;
      try {
        s = await widget.gateway.startSignIn(_p.id, m.id);
      } catch (e) {
        if (mounted) setState(() => _error = errorText(e));
        return;
      }
      // Watch before the browser opens: Rust refuses an ended sign-in, and one can end before
      // the sheet's first frame (M1).
      final states = watchSignInNow(widget.gateway, s.id);
      try {
        await widget.host.openSignIn(s.url, s.providerName);
      } on HostError catch (e) {
        final noBrowser = e.code == 'no_browser';
        widget.gateway.cancelSignIn(s.id, noBrowser: noBrowser);
        result = noBrowser
            ? await _failure(states)
            : UiSignInState(phase: UiSignInPhase.failed, message: errorText(e));
        if (!noBrowser) unawaited(states.listen(null).cancel());
      }
      if (result == null) {
        if (!mounted) {
          unawaited(states.listen(null).cancel());
          return;
        }
        result = await showSignInSheet(
          context,
          gateway: widget.gateway,
          host: widget.host,
          signIn: s,
          states: states,
        );
      }
    } finally {
      if (mounted) setState(() => _busy = false);
    }
    if (!mounted) return;
    if (first && result?.phase == UiSignInPhase.done) await _readBudgetLine();
    if (!mounted) return;
    _showResult(result, first: first);
    await _reload();
  }

  /// The failure Rust words for a sign-in the host could not open (`Sign-in failed: no
  /// browser`); this text if Rust says nothing in time.
  Future<UiSignInState> _failure(Stream<UiSignInState> states) async {
    const fallback = UiSignInState(
      phase: UiSignInPhase.failed,
      message: 'Sign-in failed: no browser',
    );
    try {
      return await states
          .firstWhere((s) => isTerminal(s.phase))
          .timeout(const Duration(seconds: 2), onTimeout: () => fallback);
    } catch (_) {
      return fallback;
    }
  }

  /// A finished sign-in's message: a snackbar (`Done`, with the budget line when [first];
  /// `Cancelled`) or the section's error.
  void _showResult(UiSignInState? state, {bool first = false}) {
    final message = state?.message;
    if (state == null || message == null) return;
    switch (state.phase) {
      case UiSignInPhase.done:
        _tell(message, budgetLine: first);
      case UiSignInPhase.cancelled:
        _tell(message);
      case UiSignInPhase.failed || UiSignInPhase.timedOut:
        setState(() => _error = message);
      case UiSignInPhase.waiting || UiSignInPhase.exchanging:
        break;
    }
  }

  Future<void> _signOut() async {
    if (_busy) return;
    final name = _p.name;
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        content: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              'Sign out of $name? Conversations that use $name will ask you '
              'to choose another model.',
            ),
            if (_p.activeMethod == 'openrouter_oauth') ...[
              const SizedBox(height: 8),
              const Text(
                'The key stays on your OpenRouter account; delete it at '
                'openrouter.ai/keys if you no longer need it.',
              ),
            ],
          ],
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text('Sign out'),
          ),
        ],
      ),
    );
    if (ok != true || !mounted) return;
    await _run(
      () => widget.gateway.removeProviderCredential(_p.id),
      'Signed out of $name.',
    );
  }

  /// The tile of OAuth method [m] (Copy: the helper under the label).
  Widget _oauth(UiAuthMethod m) {
    final helper = switch (m.id) {
      'chatgpt' =>
        'Uses your ChatGPT Plus or Pro plan. Requests go to api.openai.com.',
      'openrouter_oauth' =>
        'Creates an OpenRouter key on your account and stores it here.',
      _ => null,
    };
    final active = _p.activeMethod == m.id;
    return ListTile(
      title: Text(m.label),
      subtitle: helper == null && !active
          ? null
          : Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                if (helper != null) Text(helper),
                if (active) Text(_p.statusText),
              ],
            ),
      trailing: active
          ? OutlinedButton(
              onPressed: _busy ? null : _signOut,
              child: const Text('Sign out'),
            )
          : null,
      onTap: _busy ? null : () => _signIn(m),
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
          if (_p.kind == 'extension' && _p.keyHint != null) ...[
            const SizedBox(height: 8),
            AgentContentFrame(capped: false, child: Text('Key: ${_p.keyHint}')),
          ],
          if (_budgetLine case final line?) ...[
            const SizedBox(height: 8),
            Text(line, style: Theme.of(context).textTheme.bodySmall),
          ],
          const SizedBox(height: 12),
          Wrap(
            alignment: WrapAlignment.end,
            spacing: 8,
            children: [
              if (_p.activeMethod == 'api_key')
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
    final fromExtension = _p.kind == 'extension';
    return SectionScaffold(
      title: fromExtension ? 'Provider' : _p.name,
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
          if (fromExtension)
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 16, 16, 0),
              child: AgentContentFrame(
                capped: false,
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    Text(
                      _p.name,
                      style: Theme.of(context).textTheme.titleMedium,
                    ),
                    Text('From extension ${_p.extensionName}'),
                  ],
                ),
              ),
            ),
          if (_p.methods.isEmpty && fromExtension)
            const Padding(
              padding: EdgeInsets.fromLTRB(16, 16, 16, 0),
              child: Text('This provider takes no key.'),
            ),
          if (_p.methods.isNotEmpty) const _SectionHeader('Sign in'),
          for (final m in _p.methods) ...[
            if (m.kind == UiAuthKind.apiKey) ...[
              ListTile(title: Text(m.label)),
              _apiKey(m),
            ] else
              _oauth(m),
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
              fromExtension
                  ? '${modelsText(_p.modelCount)} from the extension'
                  : "${modelsText(_p.modelCount)} in PiDroid's built-in list",
            ),
          ),
          if (_p.canRefreshModels)
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 8, 16, 0),
              child: Align(
                alignment: AlignmentDirectional.centerStart,
                child: OutlinedButton.icon(
                  // A provider that takes a key has no list to fetch until one is stored.
                  onPressed: _busy || (_p.takesKey && !_p.hasKey)
                      ? null
                      : () => _run(
                          () => widget.gateway.refreshProviderModels(_p.id),
                          'Models refreshed.',
                        ),
                  icon: const Icon(Icons.refresh),
                  label: const Text('Refresh models'),
                ),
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
