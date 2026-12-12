import 'dart:async';

// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../gateway/gateway.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import 'settings_page.dart';

/// Settings → Extensions (spec §7.6; plan 2a Task 9): one row per installed extension with
/// its active version or **Off**. A row expands to its versions, newest last: **Use this
/// version** (a rollback or an enable) and, on the active one, **Turn off**. A version's load
/// error is Rust's text, shown as plain text. Every value here is the store's (Rust-checked
/// names and versions), refreshed on each [Gateway.watchExtensions] event; one change runs at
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

  Future<void> _setActive(String name, String? version) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await widget.gateway.setExtensionActive(name, version);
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
                title: Text(e.name),
                subtitle: Text(e.active ?? 'Off'),
                children: [
                  for (final v in e.versions)
                    Padding(
                      key: ValueKey('ext:${e.name}@${v.version}'),
                      padding: const EdgeInsets.fromLTRB(16, 0, 16, 12),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          Text(
                            v.version == e.active
                                ? '${v.version} (active)'
                                : v.version,
                            style: theme.textTheme.titleSmall,
                          ),
                          Text(
                            'Installed ${formatTime(v.installedMs)} · '
                            '${v.digest12}',
                          ),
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
