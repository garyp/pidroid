import 'dart:async';

// Flutter 3.47 deprecated this library for package:material_ui, a separate copy of Material.
// a2ui_flutter 0.5.0 and flutter_markdown_plus 1.0.12 build on this one, and one Theme must
// reach both, so the app stays on it.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import 'gateway/gateway.dart';
import 'host.dart';
import 'src/rust/ui/api.dart';

/// The app: Material 3, light and dark from the system.
class PidroidApp extends StatelessWidget {
  const PidroidApp({super.key, required this.gateway, required this.host});

  final Gateway gateway;
  final Host host;

  @override
  Widget build(BuildContext context) {
    const seed = Colors.indigo;
    return MaterialApp(
      title: 'PiDroid',
      theme: ThemeData(colorSchemeSeed: seed, brightness: Brightness.light),
      darkTheme: ThemeData(colorSchemeSeed: seed, brightness: Brightness.dark),
      themeMode: ThemeMode.system,
      home: StatusPage(gateway: gateway),
    );
  }
}

/// The core's status line (`PiDroid: <status>`, and its error).
class StatusPage extends StatefulWidget {
  const StatusPage({super.key, required this.gateway});

  final Gateway gateway;

  @override
  State<StatusPage> createState() => _StatusPageState();
}

class _StatusPageState extends State<StatusPage> {
  UiStatus? _status;
  StreamSubscription<UiStatus>? _sub;

  @override
  void initState() {
    super.initState();
    _status = widget.gateway.statusNow();
    _sub = widget.gateway.status().listen((s) {
      debugPrint('PidroidUi status=${s.status}');
      setState(() => _status = s);
    }, onError: (Object e) => debugPrint('PidroidUi status error: $e'));
  }

  @override
  void dispose() {
    _sub?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final s = _status;
    final theme = Theme.of(context);
    return Scaffold(
      body: SafeArea(
        child: Padding(
          padding: const EdgeInsets.all(16),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                'PiDroid: ${s?.status ?? 'not initialized'}',
                style: theme.textTheme.titleMedium,
              ),
              if (s?.error case final error?)
                Padding(
                  padding: const EdgeInsets.only(top: 8),
                  child: SelectableText(
                    error,
                    style: TextStyle(color: theme.colorScheme.error),
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }
}
