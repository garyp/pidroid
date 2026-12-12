// Flutter 3.47 deprecated this library; see lib/shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

/// Sets up a live test binding (the emulator suite's [IntegrationTestWidgetsFlutterBinding])
/// so that pointer events the framework makes itself reach the app.
///
/// A [Navigator] cancels the active pointers when it pushes a route
/// (`NavigatorState._cancelActivePointers`), e.g. the long-press sheet that opens while the
/// test's finger is still down. That [PointerCancelEvent] is flushed from a microtask, outside
/// the test's pointer source, so a live binding takes it for a device event: by default it
/// drops the pointer's hit test and hands the cancel to the [WidgetTester] (which only prints
/// finders), not to the gesture recognizers. The test's own pointer-up then finds no hit test
/// and is dropped too, so the pressed row's tap and long-press recognizers stay on that dead
/// pointer and the row ignores every later tap (J14 in docs/testing/user-journeys.md). With
/// device events propagated, the cancel resets them as it does in the app. It also lets the
/// run's driver tap the app's screen (`DRIVE tap`), which a live binding drops otherwise.
void configureLiveBinding(LiveTestWidgetsFlutterBinding binding) {
  binding.shouldPropagateDevicePointerEvents = true;
}
