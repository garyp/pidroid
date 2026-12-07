// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/settings/sign_in_sheet.dart';
import 'package:pidroid/src/rust/ui/api.dart' show UiError;
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'fake_gateway.dart';

const _signIn = UiSignIn(
  id: 'signin-1',
  url: 'https://example.test/authorize',
  providerName: 'OpenAI',
  methodLabel: 'Sign in with ChatGPT',
  expiresAtMs: 1,
);

/// Opens the sheet from a button; [result] holds what it popped with.
Future<void> _open(
  WidgetTester tester,
  FakeGateway gateway,
  FakeHost host,
  List<UiSignInState?> result, {
  Duration pasteAfter = const Duration(seconds: 20),
}) async {
  tester.view.physicalSize = const Size(800, 1600);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    MaterialApp(
      home: Builder(
        builder: (context) => Scaffold(
          body: TextButton(
            onPressed: () async => result.add(
              await showSignInSheet(
                context,
                gateway: gateway,
                host: host,
                signIn: _signIn,
                states: watchSignInNow(gateway, _signIn.id),
                pasteAfter: pasteAfter,
              ),
            ),
            child: const Text('open'),
          ),
        ),
      ),
    ),
  );
  await tester.tap(find.text('open'));
  // The progress indicator never settles: pump the sheet in.
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 500));
}

void main() {
  testWidgets('waiting_text_and_cancel', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost();
    final result = <UiSignInState?>[];
    await _open(tester, gateway, host, result);
    expect(find.text('Waiting for OpenAI in your browser…'), findsOneWidget);
    expect(find.byType(LinearProgressIndicator), findsOneWidget);
    expect(gateway.calls, contains('watchSignIn(signin-1)'));
    await tester.tap(find.text('Cancel'));
    await tester.pump();
    expect(gateway.calls, contains('cancelSignIn(signin-1, noBrowser: false)'));
    // Rust answers with the terminal state; the sheet closes with it.
    gateway.signInStates.add(
      const UiSignInState(
        phase: UiSignInPhase.cancelled,
        message: 'Sign-in cancelled.',
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('Waiting for OpenAI in your browser…'), findsNothing);
    expect(result.single?.phase, UiSignInPhase.cancelled);
    expect(result.single?.message, 'Sign-in cancelled.');
    expect(host.calls, contains('endSignIn'));
  });

  testWidgets('done_pops_with_message', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost();
    final result = <UiSignInState?>[];
    await _open(tester, gateway, host, result);
    gateway.signInStates.add(
      const UiSignInState(phase: UiSignInPhase.exchanging),
    );
    await tester.pump();
    // Not terminal: the sheet stays.
    expect(find.text('Waiting for OpenAI in your browser…'), findsOneWidget);
    expect(result, isEmpty);
    gateway.signInStates.add(
      const UiSignInState(
        phase: UiSignInPhase.done,
        message: 'Signed in to OpenAI.',
      ),
    );
    await tester.pumpAndSettle();
    expect(result.single?.phase, UiSignInPhase.done);
    expect(result.single?.message, 'Signed in to OpenAI.');
    expect(host.calls.where((c) => c == 'endSignIn'), isNotEmpty);
  });

  testWidgets('failed_shows_reason', (tester) async {
    final gateway = FakeGateway();
    final result = <UiSignInState?>[];
    await _open(tester, gateway, FakeHost(), result);
    gateway.signInStates.add(
      const UiSignInState(
        phase: UiSignInPhase.failed,
        message: 'Sign-in failed: HTTP 500',
      ),
    );
    await tester.pumpAndSettle();
    expect(result.single?.phase, UiSignInPhase.failed);
    expect(result.single?.message, 'Sign-in failed: HTTP 500');
  });

  testWidgets('paste_after_20s', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost();
    final result = <UiSignInState?>[];
    await _open(tester, gateway, host, result);
    expect(find.text("Browser didn't come back?"), findsNothing);
    await tester.pump(const Duration(seconds: 19));
    expect(find.text("Browser didn't come back?"), findsNothing);
    await tester.pump(const Duration(seconds: 2));
    expect(find.text("Browser didn't come back?"), findsOneWidget);
    await tester.tap(find.text("Browser didn't come back?"));
    await tester.pump(const Duration(milliseconds: 500));
    final field = find.widgetWithText(
      TextField,
      'Paste the address from the browser',
    );
    expect(field, findsOneWidget);
    await tester.enterText(field, 'http://127.0.0.1:1455/auth/callback?code=x');
    // A refusal shows under the field, and the sheet stays.
    gateway.finishSignInError = const UiError(
      code: 'failed',
      message: "Sign-in failed: the pasted address is not this sign-in's",
    );
    await tester.tap(find.widgetWithText(FilledButton, 'Continue'));
    await tester.pump(const Duration(milliseconds: 500));
    expect(
      gateway.calls,
      contains(
        'finishSignIn(signin-1, http://127.0.0.1:1455/auth/callback?code=x)',
      ),
    );
    expect(
      find.text("Sign-in failed: the pasted address is not this sign-in's"),
      findsOneWidget,
    );
    expect(result, isEmpty);
    // Accepted: Rust ends the sign-in, and the state closes the sheet.
    gateway.finishSignInError = null;
    await tester.tap(find.widgetWithText(FilledButton, 'Continue'));
    await tester.pump(const Duration(milliseconds: 500));
    expect(
      find.text("Sign-in failed: the pasted address is not this sign-in's"),
      findsNothing,
    );
    gateway.signInStates.add(
      const UiSignInState(
        phase: UiSignInPhase.done,
        message: 'Signed in to OpenAI.',
      ),
    );
    await tester.pumpAndSettle();
    expect(result.single?.phase, UiSignInPhase.done);
  });

  testWidgets('dispose_ends_sign_in', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost();
    await _open(tester, gateway, host, []);
    await tester.pumpWidget(const SizedBox());
    expect(host.calls, contains('endSignIn'));
  });
}
