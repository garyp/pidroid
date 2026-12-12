import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart';

import 'charts/charts_catalog.dart';
import 'gateway/rust_gateway.dart';
import 'home/surface_view.dart';
import 'host.dart';
import 'settings/about_page.dart';
import 'shell.dart';
import 'src/rust/frb_generated.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  // Opens libpidroid_core.so, which the process already loaded: it attaches to the App the
  // JNI init installed.
  await RustLib.init();
  // The charts catalog document is an asset; a missing or invalid one stops the app here.
  await loadChartsCatalog();
  // A surface that throws while it builds replaces only its own tile.
  ErrorWidget.builder = surfaceErrorWidgetBuilder(ErrorWidget.builder);
  // Settings → About → Third-party notices: one entry per package (scripts/gen-notices.mjs).
  LicenseRegistry.addLicense(bundledNotices);
  runApp(PidroidApp(gateway: RustGateway(), host: ChannelHost()));
}
