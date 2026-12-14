import 'dart:async';
import 'dart:io';

import 'package:pidroid/charts/charts_catalog.dart';

/// Installs the charts catalog before each test file runs, as main() does. It reads the asset
/// file directly (tests run in the package root), so no test binding is initialised here: a
/// test file may need a different one (for example the live binding).
Future<void> testExecutable(FutureOr<void> Function() testMain) async {
  installChartsCatalog(File(chartsCatalogAsset).readAsStringSync());
  await testMain();
}
