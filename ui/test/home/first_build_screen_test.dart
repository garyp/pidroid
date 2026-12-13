// ignore_for_file: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/home/first_build_screen.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import '../fake_gateway.dart';

const _bundling = UiJsBuildStatus(
  state: UiJsBuildState.building,
  phase: 'bundling',
  message: '',
  retryable: false,
);
const _compiling = UiJsBuildStatus(
  state: UiJsBuildState.building,
  phase: 'compiling',
  message: '',
  retryable: false,
);
const _idle = UiJsBuildStatus(
  state: UiJsBuildState.idle,
  phase: '',
  message: '',
  retryable: false,
);

UiJsBuildStatus _failed({required bool retryable}) => UiJsBuildStatus(
  state: UiJsBuildState.failed,
  phase: '',
  message: 'Preparing PiDroid was stopped. Try again.',
  retryable: retryable,
);

Future<FakeGateway> _pump(WidgetTester tester) async {
  final gateway = FakeGateway();
  await tester.pumpWidget(
    MaterialApp(
      home: FirstBuildGate(
        gateway: gateway,
        child: const Scaffold(body: Text('the app')),
      ),
    ),
  );
  return gateway;
}

void main() {
  testWidgets('first_build_screen_shows_phase_and_retry', (tester) async {
    final gateway = await _pump(tester);
    expect(find.text('the app'), findsOneWidget);

    // Building: the phase's text, in its order.
    gateway.jsBuildController.add(_bundling);
    await tester.pump(firstBuildDelay + const Duration(milliseconds: 10));
    expect(
      find.text('Preparing PiDroid for this phone: bundling…'),
      findsOneWidget,
    );
    expect(find.byType(LinearProgressIndicator), findsOneWidget);
    expect(find.text('Retry'), findsNothing);
    gateway.jsBuildController.add(_compiling);
    await tester.pump();
    expect(
      find.text('Preparing PiDroid for this phone: compiling…'),
      findsOneWidget,
    );

    // Failed and retryable: the message and a Retry button that asks the core.
    gateway.jsBuildController.add(_failed(retryable: true));
    await tester.pump();
    expect(
      find.text('Preparing PiDroid was stopped. Try again.'),
      findsOneWidget,
    );
    await tester.tap(find.text('Retry'));
    await tester.pump();
    expect(gateway.calls, contains('retryJsBuild'));

    // Failed for good: the message, no Retry.
    gateway.jsBuildController.add(_failed(retryable: false));
    await tester.pump();
    expect(find.text('Retry'), findsNothing);
    expect(find.textContaining('Trying again will not help'), findsOneWidget);

    // Done: the screen goes away.
    gateway.jsBuildController.add(_idle);
    await tester.pump();
    expect(find.byType(FirstBuildScreen), findsNothing);
    expect(find.text('the app'), findsOneWidget);
  });

  testWidgets('a failure with saved code changes active offers going back', (
    tester,
  ) async {
    final gateway = FakeGateway()
      ..nextJsGenerations = const [
        UiJsGeneration(
          id: 1,
          createdMs: 1,
          description: 'An edit',
          active: true,
        ),
      ];
    await tester.pumpWidget(
      MaterialApp(
        home: FirstBuildGate(
          gateway: gateway,
          child: const Scaffold(body: Text('the app')),
        ),
      ),
    );
    gateway.jsBuildController.add(_failed(retryable: false));
    await tester.pump(firstBuildDelay + const Duration(milliseconds: 10));
    await tester.pump();
    // Rollback is reachable, and the screen does not tell the user to delete their data.
    expect(find.text('Go back to the original code'), findsOneWidget);
    expect(find.textContaining('delete'), findsNothing);
    expect(find.textContaining('Reinstall'), findsNothing);
    await tester.tap(find.text('Go back to the original code'));
    await tester.pump();
    expect(
      gateway.calls,
      containsAllInOrder(['setJsGeneration(null)', 'retryJsBuild']),
    );
  });

  testWidgets('with no saved code changes a failure offers no rollback', (
    tester,
  ) async {
    final gateway = await _pump(tester);
    gateway.jsBuildController.add(_failed(retryable: false));
    await tester.pump(firstBuildDelay + const Duration(milliseconds: 10));
    await tester.pump();
    expect(find.text('Go back to the original code'), findsNothing);
    expect(find.textContaining('Reinstall'), findsOneWidget);
  });

  testWidgets('a quick build never flashes the screen', (tester) async {
    final gateway = await _pump(tester);
    gateway.jsBuildController.add(
      const UiJsBuildStatus(
        state: UiJsBuildState.building,
        phase: 'checking',
        message: '',
        retryable: false,
      ),
    );
    await tester.pump(const Duration(milliseconds: 100));
    expect(find.byType(FirstBuildScreen), findsNothing);
    gateway.jsBuildController.add(_idle);
    // The delay passes with nothing building: still no screen.
    await tester.pump(firstBuildDelay * 2);
    expect(find.byType(FirstBuildScreen), findsNothing);
  });

  testWidgets('with no core attached only the app shows', (tester) async {
    final gateway = FakeGateway()
      ..detached = const UiError(code: 'not_running', message: 'no core');
    await tester.pumpWidget(
      MaterialApp(
        home: FirstBuildGate(
          gateway: gateway,
          child: const Scaffold(body: Text('the app')),
        ),
      ),
    );
    await tester.pump(firstBuildDelay * 2);
    expect(find.text('the app'), findsOneWidget);
    expect(find.byType(FirstBuildScreen), findsNothing);
  });
}
