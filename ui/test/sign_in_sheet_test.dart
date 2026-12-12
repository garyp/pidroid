// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/settings/sign_in_sheet.dart';
import 'package:pidroid/src/rust/ui/api.dart' show UiError;
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/arming.dart';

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

/// A page whose button runs [startMcpSignIn] for `docs`.
Future<void> _openMcp(
  WidgetTester tester,
  FakeGateway gateway,
  FakeHost host,
) async {
  tester.view.physicalSize = const Size(800, 1600);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    MaterialApp(
      home: Builder(
        builder: (context) => Scaffold(
          body: TextButton(
            onPressed: () => startMcpSignIn(context, gateway, host, 'docs'),
            child: const Text('open'),
          ),
        ),
      ),
    ),
  );
  await tester.tap(find.text('open'));
  // The progress indicator never settles: pump the finding sheet in.
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 500));
}

const _finding = "Finding docs's sign-in page…";
const _confirm = 'Sign in to docs at as.test?';

/// Pumps the confirm sheet in, then [after] more.
Future<void> _toConfirm(WidgetTester tester, {Duration? after}) async {
  // The start answers (no delay set), the finding sheet leaves, the confirm sheet slides in.
  for (var i = 0; i < 4; i++) {
    await tester.pump(const Duration(milliseconds: 200));
  }
  expect(find.text(_confirm), findsOneWidget);
  if (after != null) {
    await tester.pump(after);
    await tester.pump();
  }
}

/// Past the arming delay, with frames to see the card fully shown.
const _armed = Duration(milliseconds: 700);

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

  testWidgets('finding_then_confirm_then_waiting', (tester) async {
    final gateway = FakeGateway()..mcpSignInDelay = const Duration(seconds: 3);
    final host = FakeHost();
    await _openMcp(tester, gateway, host);
    expect(gateway.calls, contains('startMcpSignIn(docs)'));
    expect(find.text(_finding), findsOneWidget);
    expect(find.text(_confirm), findsNothing);
    await tester.pump(const Duration(seconds: 2));
    expect(find.text(_finding), findsOneWidget);
    await tester.pump(const Duration(seconds: 1));
    await _toConfirm(tester, after: _armed);
    expect(find.text(_finding), findsNothing);
    expect(find.text('PiDroid opens as.test in your browser.'), findsOneWidget);
    expect(gateway.calls, contains('watchSignIn(mcp-signin-1)'));
    expect(host.calls.where((c) => c.startsWith('openSignIn')), isEmpty);
    await tester.tap(find.widgetWithText(FilledButton, 'Continue'));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 500));
    expect(
      host.calls,
      contains('openSignIn(https://as.test/authorize?client_id=x, docs)'),
    );
    expect(find.text(_confirm), findsNothing);
    expect(find.text('Waiting for docs in your browser…'), findsOneWidget);
    gateway.signInStates.add(
      const UiSignInState(
        phase: UiSignInPhase.done,
        message: 'Signed in to docs.',
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('Waiting for docs in your browser…'), findsNothing);
    expect(find.text('Signed in to docs.'), findsOneWidget);
  });

  testWidgets('start_failure_shows_rust_text', (tester) async {
    final gateway = FakeGateway()
      ..mcpSignInError = const UiError(
        code: 'failed',
        message: 'Sign-in failed: docs does not say where to sign in',
      );
    await _openMcp(tester, gateway, FakeHost());
    await tester.pumpAndSettle();
    expect(find.text(_finding), findsNothing);
    expect(find.text(_confirm), findsNothing);
    expect(
      find.text('Sign-in failed: docs does not say where to sign in'),
      findsOneWidget,
    );
  });

  testWidgets('cancel_while_finding', (tester) async {
    final gateway = FakeGateway()..mcpSignInDelay = const Duration(seconds: 30);
    final host = FakeHost();
    await _openMcp(tester, gateway, host);
    expect(find.text(_finding), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('cancelMcpSignInStart'));
    expect(find.text(_finding), findsNothing);
    expect(find.text(_confirm), findsNothing);
    expect(find.text('Sign-in cancelled.'), findsOneWidget);
    expect(host.calls, isEmpty);
    // The fake's start timer has nothing left to do.
    await tester.pump(const Duration(seconds: 30));
  });

  testWidgets('confirm_cancel_cancels_session', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost();
    await _openMcp(tester, gateway, host);
    await _toConfirm(tester, after: _armed);
    await tester.tap(find.widgetWithText(TextButton, 'Cancel'));
    await tester.pumpAndSettle();
    expect(
      gateway.calls,
      contains('cancelSignIn(mcp-signin-1, noBrowser: false)'),
    );
    expect(find.text(_confirm), findsNothing);
    expect(host.calls.where((c) => c.startsWith('openSignIn')), isEmpty);
    expect(find.text('Sign-in cancelled.'), findsOneWidget);
  });

  testWidgets('confirm_closes_when_the_session_ends', (tester) async {
    // Final review M6: the session times out while the confirm sheet is open.
    final gateway = FakeGateway();
    final host = FakeHost();
    await _openMcp(tester, gateway, host);
    await _toConfirm(tester, after: _armed);
    gateway.signInStates.add(
      const UiSignInState(
        phase: UiSignInPhase.timedOut,
        message: 'Sign-in timed out. Try again.',
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text(_confirm), findsNothing);
    expect(find.text('Sign-in timed out. Try again.'), findsOneWidget);
    expect(find.text('Sign-in cancelled.'), findsNothing);
    expect(host.calls.where((c) => c.startsWith('openSignIn')), isEmpty);
    expect(find.text('Waiting for docs in your browser…'), findsNothing);
    expect(host.shieldCalls, ['setCardShield(true)', 'setCardShield(false)']);
  });

  testWidgets('confirm_continue_armed_after_delay', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost();
    await _openMcp(tester, gateway, host);
    await _toConfirm(tester);
    // Before Arming.delay: the tap does nothing.
    await tester.tap(find.widgetWithText(FilledButton, 'Continue'));
    await tester.pump();
    expect(find.text(_confirm), findsOneWidget);
    expect(host.calls.where((c) => c.startsWith('openSignIn')), isEmpty);
    await tester.pump(Arming.delay);
    await tester.pump();
    await tester.tap(find.widgetWithText(FilledButton, 'Continue'));
    await tester.pump();
    expect(host.calls.where((c) => c.startsWith('openSignIn')), hasLength(1));
    await tester.pump(const Duration(milliseconds: 500));
    expect(find.text('Waiting for docs in your browser…'), findsOneWidget);
  });

  testWidgets('confirm_sheet_holds_shield', (tester) async {
    // Released on cancel.
    var gateway = FakeGateway()..mcpSignInDelay = const Duration(seconds: 1);
    var host = FakeHost();
    await _openMcp(tester, gateway, host);
    expect(find.text(_finding), findsOneWidget);
    expect(host.shieldCalls, isEmpty, reason: 'not while finding');
    await tester.pump(const Duration(seconds: 1));
    await _toConfirm(tester, after: _armed);
    expect(host.shieldCalls, ['setCardShield(true)']);
    await tester.tap(find.widgetWithText(TextButton, 'Cancel'));
    await tester.pumpAndSettle();
    expect(host.shieldCalls, ['setCardShield(true)', 'setCardShield(false)']);

    // Released on pop (Continue): the waiting sheet holds none.
    await tester.pumpWidget(const SizedBox());
    gateway = FakeGateway();
    host = FakeHost();
    await _openMcp(tester, gateway, host);
    await _toConfirm(tester, after: _armed);
    expect(host.shieldCalls, ['setCardShield(true)']);
    await tester.tap(find.widgetWithText(FilledButton, 'Continue'));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 500));
    expect(find.text('Waiting for docs in your browser…'), findsOneWidget);
    expect(host.shieldCalls, ['setCardShield(true)', 'setCardShield(false)']);

    // Released on Back, which cancels the session.
    await tester.pumpWidget(const SizedBox());
    gateway = FakeGateway();
    host = FakeHost();
    await _openMcp(tester, gateway, host);
    await _toConfirm(tester);
    expect(host.shieldCalls, ['setCardShield(true)']);
    final nav = tester.state<NavigatorState>(find.byType(Navigator).first);
    await nav.maybePop();
    await tester.pumpAndSettle();
    expect(find.text(_confirm), findsNothing);
    expect(
      gateway.calls,
      contains('cancelSignIn(mcp-signin-1, noBrowser: false)'),
    );
    expect(host.shieldCalls, ['setCardShield(true)', 'setCardShield(false)']);
  });

  testWidgets('cancel_while_finding_ends_a_late_session', (tester) async {
    final gateway = FakeGateway()
      ..mcpSignInDelay = const Duration(seconds: 1)
      ..cancelEndsMcpStart = false;
    final host = FakeHost();
    await _openMcp(tester, gateway, host);
    await tester.tap(find.text('Cancel'));
    await tester.pump();
    expect(gateway.calls, contains('cancelMcpSignInStart'));
    // The start answers with a session anyway: it is ended, never confirmed.
    await tester.pump(const Duration(seconds: 1));
    await tester.pumpAndSettle();
    expect(find.text(_finding), findsNothing);
    expect(find.text(_confirm), findsNothing);
    expect(
      gateway.calls,
      contains('cancelSignIn(mcp-signin-1, noBrowser: false)'),
    );
    expect(find.text('Sign-in cancelled.'), findsOneWidget);
    expect(host.calls, isEmpty, reason: 'no shield, no browser');
  });

  testWidgets('no_auth_host_fails_closed', (tester) async {
    final gateway = FakeGateway()
      ..mcpSignInStart = const UiSignIn(
        id: 'mcp-signin-1',
        url: 'https://as.test/authorize',
        providerName: 'docs',
        methodLabel: 'Sign in',
        expiresAtMs: 1,
      );
    final host = FakeHost();
    await _openMcp(tester, gateway, host);
    await tester.pumpAndSettle();
    expect(find.text(_finding), findsNothing);
    expect(find.textContaining('Sign in to docs'), findsNothing);
    expect(
      gateway.calls,
      contains('cancelSignIn(mcp-signin-1, noBrowser: false)'),
    );
    expect(find.text(noAuthHost), findsOneWidget);
    expect(host.calls, isEmpty, reason: 'no shield, no browser');
  });
}
