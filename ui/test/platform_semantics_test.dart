import 'package:flutter_test/flutter_test.dart';

import '../integration_test/platform_semantics.dart';

void main() {
  testWidgets('a SemanticsHandle held for the platform is not the test\'s', (
    tester,
  ) async {
    // Android accessibility on as the test ends, as while the emulator run's driver reads the
    // screen: the binding holds a SemanticsHandle for it, which flutter_test would report as
    // left undisposed.
    tester.platformDispatcher.semanticsEnabledTestValue = true;
    releasePlatformSemantics(tester);
  });
}
