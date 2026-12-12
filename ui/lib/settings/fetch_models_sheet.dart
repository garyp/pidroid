// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../agent_frame.dart';
import '../gateway/gateway.dart';
import '../src/rust/ui/api/types.dart';
import 'providers_page.dart' show modelsText;
import 'settings_page.dart';

/// Fetch models (spec decision 4, Copy "Fetch sheet") for saved custom provider [name]: asks
/// Rust for the server's list ([Gateway.fetchProviderModels]) and shows the ids, each with a
/// checkbox, none ticked, inside one [AgentContentFrame] (the ids are the server's, untrusted).
/// **Add `<n>`** stores the ticked ids ([Gateway.addProviderModels]) and shows
/// `Added <n> models.`. Returns how many were added, or null when nothing was. A refusal (a
/// `failed` fetch, `not_running`) shows Rust's text as is.
Future<int?> showFetchModelsSheet(
  BuildContext context,
  Gateway gateway,
  String name,
) => showModalBottomSheet<int>(
  context: context,
  isScrollControlled: true,
  useSafeArea: true,
  builder: (_) => FetchModelsSheet(gateway: gateway, name: name),
);

class FetchModelsSheet extends StatefulWidget {
  const FetchModelsSheet({
    super.key,
    required this.gateway,
    required this.name,
  });

  final Gateway gateway;

  /// The custom provider's name (trusted: as the user saved it and Rust checked it).
  final String name;

  @override
  State<FetchModelsSheet> createState() => _FetchModelsSheetState();
}

class _FetchModelsSheetState extends State<FetchModelsSheet> {
  UiFetchedModels? _fetched;
  final _ticked = <String>{};
  String? _error;
  bool _busy = true;

  /// An add is running: the sheet stays open until it ends, so the page learns the result.
  bool _adding = false;

  @override
  void initState() {
    super.initState();
    _fetch();
  }

  Future<void> _fetch() async {
    try {
      final fetched = await widget.gateway.fetchProviderModels(widget.name);
      if (mounted) setState(() => _fetched = fetched);
    } catch (e) {
      if (mounted) setState(() => _error = errorText(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _add() async {
    final ids = [
      for (final id in _fetched!.ids)
        if (_ticked.contains(id)) id,
    ];
    setState(() {
      _busy = true;
      _adding = true;
      _error = null;
    });
    try {
      final n = await widget.gateway.addProviderModels(widget.name, ids);
      if (!mounted) return;
      ScaffoldMessenger.of(context)
          .showSnackBar(SnackBar(content: Text('Added ${modelsText(n)}.')));
      Navigator.of(context).pop(n);
    } catch (e) {
      if (mounted) {
        setState(() {
          _error = errorText(e);
          _busy = false;
          _adding = false;
        });
      }
    }
  }

  Widget _list(UiFetchedModels f) => AgentContentFrame(
    child: Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        for (final id in f.ids)
          CheckboxListTile(
            key: ValueKey('fetched:$id'),
            dense: true,
            contentPadding: EdgeInsets.zero,
            controlAffinity: ListTileControlAffinity.leading,
            value: _ticked.contains(id),
            onChanged: _busy
                ? null
                : (on) => setState(
                    () => on == true ? _ticked.add(id) : _ticked.remove(id),
                  ),
            title: Text(id),
          ),
      ],
    ),
  );

  @override
  Widget build(BuildContext context) {
    final f = _fetched;
    final n = _ticked.length;
    // While an add runs, Back and a tap outside do not close the sheet either.
    return PopScope(
      canPop: !_adding,
      child: Padding(
        padding: EdgeInsets.fromLTRB(
          16,
          16,
          16,
          16 + MediaQuery.viewInsetsOf(context).bottom,
        ),
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Text(
                'Models on ${widget.name}',
                style: Theme.of(context).textTheme.titleLarge,
              ),
              const SizedBox(height: 8),
              if (f == null && _busy)
                const Padding(
                  padding: EdgeInsets.all(16),
                  child: Center(child: CircularProgressIndicator()),
                ),
              if (f != null) ...[
                const Text('From the server. Tick the ones to add.'),
                if (f.unsupported > 0)
                  Text('${f.unsupported} more not shown: id not supported'),
                if (f.truncated) const Text('Showing the first 200'),
                const SizedBox(height: 8),
                if (f.ids.isEmpty)
                  const Text(
                    "The server lists no models you don't already have.",
                  )
                else
                  _list(f),
              ],
              if (_error case final error?) ErrorLine(error),
              const SizedBox(height: 8),
              Wrap(
                alignment: WrapAlignment.end,
                spacing: 8,
                children: [
                  TextButton(
                    onPressed: _adding
                        ? null
                        : () => Navigator.of(context).pop(),
                    child: const Text('Cancel'),
                  ),
                  if (f != null && f.ids.isNotEmpty)
                    FilledButton(
                      onPressed: _busy || n == 0 ? null : _add,
                      child: Text(n == 0 ? 'Add' : 'Add $n'),
                    ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}
