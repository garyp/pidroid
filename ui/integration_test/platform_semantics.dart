import 'package:flutter_test/flutter_test.dart';

/// Releases the [SemanticsHandle] the binding holds for the platform; call it as a test ends.
///
/// Android accessibility is on while anything reads the screen: in the emulator run, for a moment
/// at each of the driver's reads. The binding holds a handle for as long as it is, and
/// `flutter_test` reports a handle held as a test ends as one the test left undisposed. Semantics
/// read as off from here until the test is torn down, so the platform cannot take another.
void releasePlatformSemantics(WidgetTester tester) {
  tester.platformDispatcher.semanticsEnabledTestValue = false;
  addTearDown(tester.platformDispatcher.clearSemanticsEnabledTestValue);
}
