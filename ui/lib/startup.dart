import 'package:flutter/foundation.dart';
// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import 'charts/charts_catalog.dart';
import 'gateway/rust_gateway.dart';
import 'home/surface_view.dart';
import 'host.dart';
import 'settings/about_page.dart';
import 'shell.dart';
import 'src/rust/frb_generated.dart';

/// Everything the app needs before it shows a screen. `main()` and the integration tests'
/// setUpAll both call it, so the two cannot drift. [loadCatalog] is a seam for tests.
Future<void> initApp({
  Future<void> Function() loadCatalog = loadChartsCatalog,
}) async {
  // Opens libpidroid_core.so, which the process already loaded: it attaches to the App the
  // JNI init installed.
  await RustLib.init();
  // The charts catalog document is an asset; a missing or invalid one fails here, loudly.
  try {
    await loadCatalog();
  } catch (error) {
    throw CatalogLoadFailure(error);
  }
  // A surface that throws while it builds replaces only its own tile.
  ErrorWidget.builder = surfaceErrorWidgetBuilder(ErrorWidget.builder);
  // Settings → About → Third-party notices: one entry per package (scripts/gen-notices.mjs).
  LicenseRegistry.addLicense(bundledNotices);
}

/// The charts catalog could not be loaded ([cause] says why).
class CatalogLoadFailure implements Exception {
  const CatalogLoadFailure(this.cause);

  final Object cause;

  @override
  String toString() => '$cause';
}

/// Starts the app: [init], then [PidroidApp]; when [init] throws, logs it and shows
/// [StartupErrorApp] instead of a blank window. [app] builds the app (a seam for tests).
Future<void> runPidroid({
  Future<void> Function() init = initApp,
  Widget Function()? app,
}) async {
  try {
    await init();
  } catch (error, stack) {
    FlutterError.reportError(
      FlutterErrorDetails(
        exception: error,
        stack: stack,
        library: 'pidroid startup',
        context: ErrorDescription('while starting PiDroid'),
      ),
    );
    runApp(StartupErrorApp(error: error));
    return;
  }
  runApp(
    app?.call() ?? PidroidApp(gateway: RustGateway(), host: ChannelHost()),
  );
}

/// What the user sees when startup fails.
class StartupErrorApp extends StatelessWidget {
  const StartupErrorApp({super.key, required this.error});

  final Object error;

  @override
  Widget build(BuildContext context) => MaterialApp(
    title: 'PiDroid',
    home: Scaffold(
      body: SafeArea(
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: SingleChildScrollView(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                const Text(
                  "PiDroid can't start.",
                  style: TextStyle(fontSize: 18),
                ),
                const SizedBox(height: 8),
                Text(
                  error is CatalogLoadFailure
                      ? 'The charts catalog is missing or damaged. Reinstall '
                            'PiDroid.'
                      : 'Reinstall PiDroid. If it keeps happening, send the '
                            'error below.',
                ),
                const SizedBox(height: 16),
                SelectableText('$error'),
              ],
            ),
          ),
        ),
      ),
    ),
  );
}
