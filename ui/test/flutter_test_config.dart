import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/charts/charts_catalog.dart';

/// Loads the charts catalog from its asset before each test file runs, as main() does.
Future<void> testExecutable(FutureOr<void> Function() testMain) async {
  TestWidgetsFlutterBinding.ensureInitialized();
  await loadChartsCatalog();
  await testMain();
}
