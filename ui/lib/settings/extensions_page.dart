import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../gateway/gateway.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import 'settings_page.dart';

/// Settings → Extensions (spec §7.6; plan 2a Task 9): one row per installed extension with
/// its active version or **Off** (**Off · needs an update** for one written for an older PiDroid). A row expands to its versions, newest last: **Use this
/// version** (a rollback or an enable) and, on the active one, **Turn off**. A delete icon on
/// the row removes the extension and one on each version removes that version, each after a
/// confirmation; an extension with one version has only the row's, so that it is clear the
/// whole extension goes. A version's load
/// error is Rust's text, shown as plain text. Every value here is the store's (Rust-checked
/// names and versions), refreshed on each [Gateway.watchExtensions] event; one change runs at
/// Under an older version that turning on would hand what a newer one wrote.
const olderVersionNote =
    'Data written by a newer version may not be readable by this one.';

/// a time.
class ExtensionsPage extends StatefulWidget {
  const ExtensionsPage({super.key, required this.gateway});

  final Gateway gateway;

  @override
  State<ExtensionsPage> createState() => _ExtensionsPageState();
}

class _ExtensionsPageState extends State<ExtensionsPage> {
  List<UiExtension>? _extensions;
  String? _error;
  bool _busy = false;
  StreamSubscription<List<UiExtension>>? _sub;

  @override
  void initState() {
    super.initState();
    _sub = widget.gateway.watchExtensions().listen(
      _show,
      onError: (Object e) => setState(() => _error = errorText(e)),
    );
    widget.gateway.extensions().then(
      (l) {
        // A watch event may have come first; either is the store's current list.
        if (mounted && _extensions == null) _show(l);
      },
      onError: (Object e) {
        if (mounted) setState(() => _error = errorText(e));
      },
    );
  }

  void _show(List<UiExtension> l) => setState(() => _extensions = l);

  @override
  void dispose() {
    _sub?.cancel();
    super.dispose();
  }

  /// Whether [v] runs with its packages and was installed before the version of [e] that is on.
  static bool _olderWithPackages(UiExtension e, UiExtensionVersion v) {
    final versions = [for (final each in e.versions) each.version];
    final active = e.active;
    return v.bundled &&
        active != null &&
        versions.indexOf(v.version) < versions.indexOf(active);
  }

  Future<void> _setActive(String name, String? version) =>
      _change(() => widget.gateway.setExtensionActive(name, version));

  /// Deletes [version] of [e], or with null all of it, once the user confirms.
  Future<void> _delete(UiExtension e, String? version) async {
    final turnsOff = version == null ? e.active != null : e.active == version;
    final yes = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text(
          version == null ? 'Delete ${e.name}?' : 'Delete ${e.name} $version?',
        ),
        content: Text(
          '${version == null ? 'Every version is removed.' : 'This version is removed.'}'
          '${turnsOff ? ' ${e.name} will be turned off.' : ''}',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(context).pop(true),
            child: const Text('Delete'),
          ),
        ],
      ),
    );
    if (yes != true || !mounted) return;
    await _change(() => widget.gateway.deleteExtension(e.name, version));
  }

  /// Runs one change, then reads the list again.
  Future<void> _change(Future<void> Function() change) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await change();
      final l = await widget.gateway.extensions();
      if (mounted) _show(l);
    } on UiError catch (e) {
      if (mounted) setState(() => _error = e.message);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final extensions = _extensions;
    final theme = Theme.of(context);
    return SectionScaffold(
      title: 'Extensions',
      body: ListView(
        padding: const EdgeInsets.all(16),
        children: [
          if (_error case final error?) ErrorLine(error),
          if (extensions != null && extensions.isEmpty)
            const Text('No extensions installed.'),
          for (final e in extensions ?? const <UiExtension>[])
            Card(
              key: ValueKey('ext:${e.name}'),
              child: ExpansionTile(
                title: Row(
                  children: [
                    Expanded(child: Text(e.name)),
                    IconButton(
                      tooltip: 'Delete ${e.name}',
                      icon: const Icon(Icons.delete_outline),
                      onPressed: _busy ? null : () => _delete(e, null),
                    ),
                  ],
                ),
                subtitle: Text(
                  e.active ?? (e.needsUpdate ? 'Off · needs an update' : 'Off'),
                ),
                children: [
                  if (e.wraps.isNotEmpty)
                    Padding(
                      padding: const EdgeInsets.fromLTRB(16, 0, 16, 12),
                      child: Align(
                        alignment: AlignmentDirectional.centerStart,
                        child: Text(
                          'Runs its own code around ${e.wraps.join(', ')} '
                          'and can change what '
                          '${e.wraps.length == 1 ? 'it returns' : 'they return'}.',
                        ),
                      ),
                    ),
                  for (final v in e.versions)
                    Padding(
                      key: ValueKey('ext:${e.name}@${v.version}'),
                      padding: const EdgeInsets.fromLTRB(16, 0, 16, 12),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          Row(
                            children: [
                              Expanded(
                                child: Text(
                                  v.version == e.active
                                      ? '${v.version} (active)'
                                      : v.version,
                                  style: theme.textTheme.titleSmall,
                                ),
                              ),
                              if (e.versions.length > 1)
                                IconButton(
                                  tooltip: 'Delete version ${v.version}',
                                  icon: const Icon(Icons.delete_outline),
                                  onPressed: _busy
                                      ? null
                                      : () => _delete(e, v.version),
                                ),
                            ],
                          ),
                          Text(
                            'Installed ${formatTime(v.installedMs)} · '
                            '${v.digest12}',
                          ),
                          if (_olderWithPackages(e, v))
                            const Text(olderVersionNote),
                          if (v.loadError case final err?)
                            Text(
                              err,
                              style: TextStyle(color: theme.colorScheme.error),
                            ),
                          Align(
                            alignment: AlignmentDirectional.centerEnd,
                            child: v.version == e.active
                                ? TextButton(
                                    onPressed: _busy
                                        ? null
                                        : () => _setActive(e.name, null),
                                    child: const Text('Turn off'),
                                  )
                                : TextButton(
                                    onPressed: _busy
                                        ? null
                                        : () => _setActive(e.name, v.version),
                                    child: const Text('Use this version'),
                                  ),
                          ),
                        ],
                      ),
                    ),
                ],
              ),
            ),
        ],
      ),
    );
  }
}
