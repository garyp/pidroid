// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/startup.dart';

void main() {
  testWidgets('a_failing_startup_shows_the_error_screen', (tester) async {
    final reported = <FlutterErrorDetails>[];
    final old = FlutterError.onError;
    FlutterError.onError = reported.add;
    addTearDown(() => FlutterError.onError = old);
    await tester.runAsync(
      () => runPidroid(init: () async => throw StateError('asset missing')),
    );
    await tester.pump();
    expect(find.textContaining("PiDroid can't start"), findsOneWidget);
    expect(find.textContaining('asset missing'), findsOneWidget);
    expect(find.textContaining('If it keeps happening'), findsOneWidget);
    expect(reported, hasLength(1));
  });

  testWidgets('a_catalog_failure_says_the_catalog_is_damaged', (tester) async {
    final old = FlutterError.onError;
    FlutterError.onError = (_) {};
    addTearDown(() => FlutterError.onError = old);
    await tester.runAsync(
      () => runPidroid(init: () async => throw const CatalogLoadFailure('bad')),
    );
    await tester.pump();
    expect(find.textContaining('missing or damaged'), findsOneWidget);
    expect(find.textContaining('bad'), findsOneWidget);
  });

  testWidgets('a_successful_startup_runs_the_app', (tester) async {
    await tester.runAsync(
      () => runPidroid(
        init: () async {},
        app: () => const MaterialApp(home: Text('app')),
      ),
    );
    await tester.pump();
    expect(find.text('app'), findsOneWidget);
  });
}
