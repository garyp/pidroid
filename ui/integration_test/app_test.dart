// The emulator UI test (plan 1c Task 10): the real app on the real core, in the debug build
// (the in-app mock provider answers every turn). Run with `scripts/emulator-selftest.sh ui`,
// which builds this file as the APK's entry point, passes the Home fixture as the define
// `PIDROID_HELLO_SURFACE` (base64 of `fixtures/hello_surface.json`), launches the app and reads
// the `PidroidTest` lines from logcat.
//
// The tests run in order on one data directory (a fresh install): each depends on the ones
// before it.
import 'dart:async';
import 'dart:convert';

// Flutter 3.47 deprecated this library; see lib/shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/common.dart' show Failure;
import 'package:integration_test/integration_test.dart';
import 'package:pidroid/composer.dart';
import 'package:pidroid/conversation/tool_row.dart';
import 'package:pidroid/gateway/rust_gateway.dart';
import 'package:pidroid/host.dart';
import 'package:pidroid/shell.dart';
import 'package:pidroid/src/rust/frb_generated.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/approval_card.dart';

/// Base64 of `integration_test/fixtures/hello_surface.json`, set by the `ui` suite's build.
const _helloSurfaceB64 = String.fromEnvironment('PIDROID_HELLO_SURFACE');

const _expected = 6;
var _passed = 0;
var _failed = 0;

/// The tests in order, and how long each body ran.
final _names = <String>[];
final _ms = <String, int>{};

/// How many of [_names] [_report] has logged.
var _reported = 0;

/// Logs one 1b self-test line (tag `flutter`, `PidroidTest <line>`).
void _log(String line) => debugPrint('PidroidTest $line');

/// Logs `PASS <name> (<ms> ms)` or `FAIL <name>: <error>` for each test the framework has
/// finished, in order, from the binding's results: those are recorded after the framework's
/// own post-test checks (pending timers, leftover exceptions, invariants), so a test the
/// framework fails counts as failed even when its body returned. Called before each test and
/// once all have run; a test that never got a result is logged as failed at the end.
void _report(IntegrationTestWidgetsFlutterBinding binding, {bool end = false}) {
  while (_reported < _names.length) {
    final name = _names[_reported];
    final result = binding.results[name];
    if (result == null && !end) return;
    _reported++;
    if (result is Failure || result == null) {
      _failed++;
      var text = result is Failure ? '${result.details}' : 'no result';
      text = text.replaceAll(RegExp(r'\s+'), ' ').trim();
      if (text.length > 500) text = '${text.substring(0, 500)}…';
      _log('FAIL $name: $text');
    } else {
      _passed++;
      _log('PASS $name (${_ms[name] ?? 0} ms)');
    }
  }
}

/// [body] as a test that [_report] logs once the framework has judged it. An exception the
/// framework caught while the body ran (a build or layout error) fails it too.
void pidroidTest(String name, Future<void> Function(WidgetTester) body) {
  _names.add(name);
  testWidgets(name, (tester) async {
    final watch = Stopwatch()..start();
    try {
      await body(tester);
      final caught = tester.takeException();
      if (caught != null) throw StateError('framework exception: $caught');
    } finally {
      _ms[name] = watch.elapsedMilliseconds;
    }
  });
}

/// Pumps frames until [finder] finds something, or fails after [timeout].
Future<void> waitFor(
  WidgetTester tester,
  Finder finder, {
  Duration timeout = const Duration(seconds: 20),
}) async {
  final end = DateTime.now().add(timeout);
  while (true) {
    await tester.pump(const Duration(milliseconds: 100));
    if (finder.evaluate().isNotEmpty) return;
    if (DateTime.now().isAfter(end)) {
      throw TimeoutException('not found within $timeout: $finder');
    }
  }
}

/// Text in a [Text], a [SelectableText] or Markdown's rich text.
Finder anyText(String text) => find.byWidgetPredicate((w) {
  final String? plain = switch (w) {
    Text(:final data?) => data,
    Text(:final textSpan?) => textSpan.toPlainText(),
    RichText(:final text) => text.toPlainText(),
    EditableText(:final controller) => controller.text,
    _ => null,
  };
  return plain != null && plain.contains(text);
}, description: 'text containing "$text"');

/// The app on the real core, as `main.dart` starts it.
Future<void> startApp(WidgetTester tester) async {
  await tester.pumpWidget(
    PidroidApp(gateway: RustGateway(), host: ChannelHost()),
  );
  await tester.pump();
}

Future<void> tap(WidgetTester tester, Finder finder) async {
  await waitFor(tester, finder, timeout: const Duration(seconds: 5));
  await tester.ensureVisible(finder.first);
  await tester.pump();
  await tester.tap(finder.first);
  await tester.pump();
}

/// Opens a Settings section from the Settings tab.
Future<void> openSettings(WidgetTester tester, String section) async {
  await tap(tester, find.text('Settings'));
  await tap(tester, find.text(section));
  await tester.pump(const Duration(milliseconds: 400)); // the route transition
}

/// Sets a text field's text as typing would (no IME: the binding registers no test input).
void setText(WidgetTester tester, Finder field, String text) {
  final editable = find.descendant(
    of: field,
    matching: find.byType(EditableText),
    matchRoot: true,
  );
  tester.widget<EditableText>(editable.first).controller.text = text;
}

Future<void> back(WidgetTester tester) async {
  await tester.pageBack();
  await tester.pump(const Duration(milliseconds: 400));
}

void main() {
  final binding = IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  // Opens libpidroid_core.so, which the process already loaded (the JNI init installed the App).
  setUpAll(() async => RustLib.init());
  setUp(() => _report(binding));
  tearDownAll(() {
    _report(binding, end: true);
    _log('SELFTEST DONE passed=$_passed failed=$_failed expected=$_expected');
  });

  pidroidTest('set_key_boots', (tester) async {
    await startApp(tester);
    await openSettings(tester, 'Provider key');
    final field = find.widgetWithText(TextField, 'Provider API key');
    await waitFor(tester, field, timeout: const Duration(seconds: 5));
    setText(tester, field, 'test-key');
    await tap(tester, find.widgetWithText(FilledButton, 'Save'));
    await waitFor(tester, find.text('Key saved.'));
    await back(tester);
    await tap(tester, find.text('Diagnostics'));
    await waitFor(tester, find.text('running'));
  });

  pidroidTest('home_shows_pinned_surface', (tester) async {
    if (_helloSurfaceB64.isEmpty) {
      throw StateError(
        'no PIDROID_HELLO_SURFACE define: build with scripts/emulator-selftest.sh ui',
      );
    }
    final fixture = jsonDecode(
      utf8.decode(base64.decode(_helloSurfaceB64)),
    ) as Map<String, Object?>;
    await startApp(tester);
    await RustGateway().pinSurface(
      UiSurfaceInput(
        catalogId: fixture['catalogId']! as String,
        componentsJson: jsonEncode(fixture['components']),
        dataJson: jsonEncode(fixture['data']),
        surfaceKey: 'hello',
        // The root conversation: a pin always names one.
        conversationId: '1',
      ),
    );
    await waitFor(
      tester,
      find.text('Hello from PiDroid'),
      timeout: const Duration(seconds: 2),
    );
  });

  pidroidTest('approval_inline_allow_once', (tester) async {
    await startApp(tester);
    final composer = find.byType(Composer);
    await waitFor(tester, composer, timeout: const Duration(seconds: 5));
    setText(tester, composer, 'pidroid-tool-write please');
    await tap(tester, find.byTooltip('Send'));
    final card = find.byType(ApprovalCard);
    await waitFor(
      tester,
      find.descendant(of: card, matching: anyText('/files/notes.md')),
    );
    await tap(
      tester,
      find.descendant(
        of: card,
        matching: find.widgetWithText(FilledButton, 'Allow'),
      ),
    );
    final writeRow = find.ancestor(
      of: find.text('write'),
      matching: find.byType(ToolRow),
    );
    await waitFor(
      tester,
      find.descendant(of: writeRow, matching: find.byTooltip('Done')),
    );
    await waitFor(tester, anyText('Hello there.'));
  });

  pidroidTest('inbox_empty_after_answer', (tester) async {
    await startApp(tester);
    await tap(tester, find.text('Inbox'));
    await waitFor(
      tester,
      find.text('Nothing needs you.'),
      timeout: const Duration(seconds: 5),
    );
  });

  pidroidTest('activity_lists_answer', (tester) async {
    await startApp(tester);
    await openSettings(tester, 'Activity');
    await waitFor(
      tester,
      find.text('ApprovalAnswered'),
      timeout: const Duration(seconds: 5),
    );
  });

  pidroidTest('budget_roundtrip', (tester) async {
    await startApp(tester);
    await openSettings(tester, 'Budgets');
    final requests = find.widgetWithText(TextField, 'Requests per day');
    await waitFor(tester, find.textContaining('Today ('));
    setText(tester, requests, '500');
    await tap(tester, find.widgetWithText(FilledButton, 'Save'));
    await waitFor(tester, find.text('Limits saved.'));
    await back(tester);
    await tap(tester, find.text('Budgets'));
    await waitFor(tester, find.textContaining('Today ('));
    final text = tester
        .widget<EditableText>(
          find.descendant(of: requests, matching: find.byType(EditableText)),
        )
        .controller
        .text;
    if (text != '500') throw StateError('requests limit reads "$text"');
  });
}
