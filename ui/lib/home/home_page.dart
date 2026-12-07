import 'dart:async';

// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../catalog.dart';
import '../gateway/gateway.dart';
import '../host.dart';
import '../shell.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import 'surface_view.dart';

/// Home: the pinned surfaces, in their stored order, each in its own [SurfaceView].
///
/// After the first frame that shows the first `home()` value, logs
/// `PidroidUi home_ms=<ms since the process started>` once (the cold-start measure, M2).
class HomePage extends StatefulWidget {
  const HomePage({super.key, required this.gateway, required this.host});

  final Gateway gateway;

  /// Gives the process uptime for the cold-start log, and reaches Providers' sign-in.
  final Host host;

  @override
  State<HomePage> createState() => _HomePageState();
}

class _HomePageState extends State<HomePage> {
  List<UiSurface>? _surfaces;
  String? _error;
  StreamSubscription<List<UiSurface>>? _sub;
  bool _logged = false;

  @override
  void initState() {
    super.initState();
    _sub = widget.gateway.home().listen(
      (surfaces) {
        setState(() {
          _surfaces = surfaces;
          _error = null;
        });
        _logColdStart();
      },
      onError: (Object e) =>
          setState(() => _error = e is UiError ? e.message : '$e'),
    );
  }

  void _logColdStart() {
    final host = widget.host;
    if (_logged) return;
    _logged = true;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      host.processUptimeMs().then((ms) {
        if (ms != null) debugPrint('PidroidUi home_ms=$ms');
      }, onError: (Object _) {});
    });
  }

  @override
  void dispose() {
    _sub?.cancel();
    super.dispose();
  }

  Future<void> _remove(String id) async {
    try {
      await widget.gateway.unpinSurface(id);
    } on UiError catch (e) {
      if (!mounted) return;
      ScaffoldMessenger.maybeOf(context)
          ?.showSnackBar(SnackBar(content: Text(e.message)));
    }
  }

  /// A surface's `openUrl` ([openSurfaceLink]); one tear-off, so the surfaces keep their
  /// catalogs across rebuilds.
  Future<void> _openLink(Uri url) =>
      openSurfaceLink(context, widget.gateway, widget.host, url);

  @override
  Widget build(BuildContext context) => SurfaceServices(
    gateway: widget.gateway,
    host: widget.host,
    openUrl: _openLink,
    child: _page(context),
  );

  Widget _page(BuildContext context) {
    final surfaces = _surfaces;
    if (_error case final error?) {
      return _Centered(text: error);
    }
    if (surfaces == null) return const SizedBox.shrink();
    if (surfaces.isEmpty) {
      return const _Centered(
        text: 'Nothing pinned yet. Surfaces you pin from a conversation show up here.',
      );
    }
    return ListView.separated(
      padding: const EdgeInsets.all(12),
      itemCount: surfaces.length,
      separatorBuilder: (_, _) => const SizedBox(height: 12),
      itemBuilder: (context, i) {
        final s = surfaces[i];
        return _Tile(
          key: ValueKey(s.id),
          surface: s,
          onRemove: () => _remove(s.id),
        );
      },
    );
  }
}

class _Tile extends StatelessWidget {
  const _Tile({super.key, required this.surface, required this.onRemove});

  final UiSurface surface;
  final VoidCallback onRemove;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      Align(
        alignment: AlignmentDirectional.centerEnd,
        child: PopupMenuButton<void>(
          tooltip: 'Surface options',
          icon: const Icon(Icons.more_horiz),
          itemBuilder: (_) => [
            PopupMenuItem(
              onTap: onRemove,
              child: const Text('Remove from Home'),
            ),
          ],
        ),
      ),
      SurfaceView(surface: surface, onRemove: onRemove),
    ],
  );
}

class _Centered extends StatelessWidget {
  const _Centered({required this.text});

  final String text;

  @override
  Widget build(BuildContext context) => Center(
    child: Padding(
      padding: const EdgeInsets.all(24),
      child: Text(text, textAlign: TextAlign.center),
    ),
  );
}
