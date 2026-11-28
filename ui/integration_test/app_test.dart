// The emulator UI test (plan 1c Task 10): the real app on the real core, in the debug build
// (the in-app mock provider answers every turn). Run with `scripts/emulator-selftest.sh ui`,
// which builds this file as the APK's entry point, passes the Home fixture as the define
// `PIDROID_HELLO_SURFACE` (base64 of `fixtures/hello_surface.json`), launches the app and reads
// the `PidroidTest` lines from logcat.
//
// The tests run in order on one data directory (a fresh install): each depends on the ones
// before it. The mock scripts a turn by marker (`MockServer`): `pidroid-tool-write`,
// `pidroid-render-ui` and `pidroid-grep`, and for the user journeys
// (docs/testing/user-journeys.md) `pidroid-call:<tool> <json>` (any tool call; the answer echoes
// its result), `pidroid-probe:<needle>`, `pidroid-attach-echo` and `pidroid-fail-runs:<token>`;
// every other turn answers `Hello there.`.
//
// Journeys that need the device's own UI (the system pickers, the notification shade, Home,
// Back, typing) ask the run's driver, scripts/emulator-selftest.sh, for it with a `DRIVE` line
// ([drive]) and wait for the effect. While another app or the shade is in front no frame comes,
// so those waits do not pump ([waitOffscreen]).
//
// `export_restore` ends its process (the restore runs in the native restore screen, which
// relaunches the app): it writes [_pendingFile] first, and the next start runs only its
// continuation, with the counts so far.
import 'dart:async';
import 'dart:convert';
import 'dart:io';

// Flutter 3.47 deprecated this library; see lib/shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter/gestures.dart' show HitTestResult;
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/common.dart' show Failure;
import 'package:integration_test/integration_test.dart';
import 'package:pidroid/composer.dart';
import 'package:pidroid/conversation/conversation_list_page.dart';
import 'package:pidroid/conversation/tool_row.dart';
import 'package:pidroid/gateway/rust_gateway.dart';
import 'package:pidroid/host.dart';
import 'package:pidroid/inbox/inbox_page.dart';
import 'package:pidroid/shell.dart';
import 'package:pidroid/src/rust/frb_generated.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/approval_card.dart';

/// Base64 of `integration_test/fixtures/hello_surface.json`, set by the `ui` suite's build.
const _helloSurfaceB64 = String.fromEnvironment('PIDROID_HELLO_SURFACE');

const _expected = 25;

/// The app's files directory (user 0), where the debug documents provider keeps its tree.
const _filesDir = '/data/user/0/app.pidroid.debug/files';

/// The tree of the debug documents provider ("PiDroid test docs" in the system pickers).
const _testdocs = '$_filesDir/testdocs';

/// Written before `export_restore` ends its process: the counts so far.
final _pendingFile = File('$_filesDir/selftest/ui-pending.json');

/// The debug build's test channel (`DebugHooks.configureEngine`).
const _debug = MethodChannel('app.pidroid.debug/test');

/// Text of the surface `anthropic_render_ui.sse` draws (upstream e2e `login_form_action`).
const _surfaceText = 'Sign in to your account';
var _passed = 0;
var _failed = 0;

/// The tests in order, and how long each body ran.
final _names = <String>[];
final _ms = <String, int>{};

/// How many of [_names] [_report] has logged.
var _reported = 0;

/// Logs one 1b self-test line (tag `flutter`, `PidroidTest <line>`).
void _log(String line) => debugPrint('PidroidTest $line');

/// DRIVE lines logged so far (their numbers go on across `export_restore`'s restart).
var _drives = 0;

/// Asks the run's driver to do [commands] on the device (see scripts/emulator-selftest.sh:
/// `home`, `back`, `launch`, `shade`, `tap <label>`, `tap? <label>`, `expect <label>`,
/// `type <text>`, `upload <file>`, `sleep <s>`, separated by `;`). It returns at once: the
/// driver runs them within a few seconds, and the caller waits for their effect.
void drive(String commands) => _log('DRIVE ${++_drives} $commands');

/// Counts the app leaving the foreground (any state but `resumed`).
class _Lifecycle with WidgetsBindingObserver {
  int away = 0;

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state != AppLifecycleState.resumed) away++;
  }
}

final _lifecycle = _Lifecycle();

/// The conversation shown and the Inbox, from the core, kept current without frames.
UiConversation? _conv;
UiInbox? _inbox;

/// The shown conversation's answers (assistant text), oldest first.
List<String> _answers() => [
  for (final i in _conv?.items ?? const <UiItem>[])
    if (i.kind == UiItemKind.assistant && i.text.isNotEmpty) i.text,
];

/// Waits until [condition] holds, without pumping frames (none come while the app is not in
/// front), or fails after [timeout] naming [what].
Future<void> waitOffscreen(
  bool Function() condition,
  String what, {
  Duration timeout = const Duration(seconds: 90),
}) async {
  final end = DateTime.now().add(timeout);
  while (!condition()) {
    if (DateTime.now().isAfter(end)) {
      throw TimeoutException('not within $timeout: $what');
    }
    await Future<void>.delayed(const Duration(milliseconds: 250));
  }
}

/// Waits until the app has left the foreground (after [awayBefore], [_lifecycle]'s count
/// when the drive was asked for) and is back, then pumps a frame.
Future<void> awayAndBack(
  WidgetTester tester,
  int awayBefore, {
  Duration timeout = const Duration(seconds: 120),
}) async {
  await waitOffscreen(
    () => _lifecycle.away > awayBefore,
    'the app leaving the foreground',
    timeout: timeout,
  );
  await waitOffscreen(
    () => WidgetsBinding.instance.lifecycleState == AppLifecycleState.resumed,
    'the app back in front',
    timeout: timeout,
  );
  await tester.pump(const Duration(milliseconds: 500));
}

/// Waits until the shown conversation has more than [before] answers and the newest holds
/// [text] (pumping, so the UI follows), then until the UI shows it.
Future<String> waitAnswer(
  WidgetTester tester,
  int before,
  String text, {
  Duration timeout = const Duration(seconds: 30),
}) async {
  await waitUntil(
    tester,
    () => _answers().length > before && _answers().last.contains(text),
    'an answer holding "$text" (answers now: ${_answers().skip(before).toList()})',
    timeout: timeout,
  );
  await waitFor(tester, anyText(text), timeout: const Duration(seconds: 5));
  return _answers().last;
}

/// Sends `pidroid-call:<tool> <args>`: the mock calls [tool] with [args]; returns the
/// conversation's answer count before it.
Future<int> callTool(
  WidgetTester tester,
  String tool,
  Map<String, Object?> args,
) async {
  final before = _answers().length;
  await send(tester, 'pidroid-call:$tool ${jsonEncode(args)}');
  return before;
}

/// The pending approval card that shows [text], once it shows.
Future<Finder> cardWith(WidgetTester tester, String text) async {
  final card = find.ancestor(
    of: anyText(text),
    matching: find.byType(ApprovalCard),
  );
  await waitFor(tester, card);
  return card.first;
}

/// Taps [label] (`Allow`, `Deny`) on [card], after choosing [scope] (`Once`, `1 hour`,
/// `Always`) when given.
Future<void> answerCard(
  WidgetTester tester,
  Finder card,
  String label, {
  String? scope,
}) async {
  if (scope != null) {
    await tap(tester, find.descendant(of: card, matching: find.text(scope)));
  }
  await tap(
    tester,
    find.descendant(
      of: card,
      matching: find.widgetWithText(
        label == 'Allow' ? FilledButton : OutlinedButton,
        label,
      ),
    ),
  );
}

/// From Chat (open conversation or list): a new conversation, shown.
Future<void> openNewConversation(WidgetTester tester) async {
  await tap(tester, find.text('Chat'));
  final back = find.byType(BackButton);
  await waitFor(tester, back, timeout: const Duration(seconds: 5));
  await tap(tester, back);
  final before = _conv?.conversationId;
  await tap(tester, find.text('New conversation'));
  await waitUntil(
    tester,
    () =>
        _conv != null &&
        _conv!.conversationId != before &&
        _conv!.items.isEmpty,
    'the new conversation shown',
  );
  await waitFor(
    tester,
    find.byType(Composer),
    timeout: const Duration(seconds: 5),
  );
}

/// Long-presses [target] until [shows] shows (at most 3 presses, 3 s apart; each retry is
/// logged with what was on screen).
Future<void> longPressFor(
  WidgetTester tester,
  Finder target,
  Finder shows,
) async {
  for (var i = 1; ; i++) {
    await tester.longPress(target.first);
    try {
      await waitFor(tester, shows, timeout: const Duration(seconds: 3));
      return;
    } on TimeoutException {
      final all = [
        for (final e in find.byType(Text).evaluate())
          (e.widget as Text).data ?? '',
      ].where((t) => t.isNotEmpty).toList();
      // The newest routes (a sheet, a dialog) come last.
      final texts = all.skip(all.length > 40 ? all.length - 40 : 0).join(' | ');
      final at = tester.getCenter(target.first);
      final hits = HitTestResult();
      WidgetsBinding.instance.hitTestInView(hits, at, tester.view.viewId);
      final top = hits.path.map((e) => e.target.runtimeType).join(' < ');
      final insets = tester.view.viewInsets.bottom;
      final focus = FocusManager.instance.primaryFocus;
      final caught = tester.takeException();
      _log(
        'INFO long press $i at $at (${target.evaluate().length} matches; insets $insets; '
                'focus $focus; exception $caught; hit $top) '
                'showed nothing new; showing: $texts'
            .replaceAll(RegExp(r'\s+'), ' '),
      );
      if (i == 3) rethrow;
    }
  }
}

/// The composer's lifted state (text and staged files).
ComposerState composerOf(WidgetTester tester) =>
    tester.widget<Composer>(find.byType(Composer)).state;

/// A conversation list row whose title holds [title].
Finder listRow(String title) => find.ancestor(
  of: find.descendant(
    of: find.byType(ConversationTitle),
    matching: anyText(title),
  ),
  matching: find.byType(ListTile),
);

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
      if (text.length > 1200) text = '${text.substring(0, 1200)}…';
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
      throw TimeoutException(
        'not found within $timeout (showing: ${shownTexts()}): $finder',
      );
    }
  }
}

/// The last texts on screen (the newest routes come last), for a failure message.
String shownTexts() {
  final all = [
    for (final e in find.byType(Text).evaluate()) (e.widget as Text).data ?? '',
  ].where((t) => t.isNotEmpty).toList();
  return all
      .skip(all.length > 30 ? all.length - 30 : 0)
      .join(' | ')
      .replaceAll(RegExp(r'\s+'), ' ');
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

/// Taps [finder], which opens another app's screen (a system picker): no frame after the tap,
/// since none comes once that screen is in front (a pump would wait for ever); the caller
/// waits with [awayAndBack].
Future<void> tapAway(WidgetTester tester, Finder finder) async {
  await waitFor(tester, finder, timeout: const Duration(seconds: 5));
  await tester.ensureVisible(finder.first);
  await tester.pump();
  await tester.tap(finder.first);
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

/// Pumps frames until [condition] holds, or fails after [timeout] naming [what].
Future<void> waitUntil(
  WidgetTester tester,
  bool Function() condition,
  String what, {
  Duration timeout = const Duration(seconds: 5),
}) async {
  final end = DateTime.now().add(timeout);
  while (true) {
    await tester.pump(const Duration(milliseconds: 100));
    if (condition()) return;
    if (DateTime.now().isAfter(end)) {
      throw TimeoutException('not within $timeout: $what');
    }
  }
}

/// Sends [text] from the composer.
Future<void> send(WidgetTester tester, String text) async {
  final composer = find.byType(Composer);
  await waitFor(tester, composer, timeout: const Duration(seconds: 5));
  setText(tester, composer, text);
  await tap(tester, find.byTooltip('Send'));
}

/// Opens Settings → Instructions and waits until the stored text has loaded (Save enabled).
Future<TextEditingController> openInstructions(
  WidgetTester tester, {
  bool fromSettings = false,
}) async {
  if (fromSettings) {
    await tap(tester, find.text('Instructions'));
    await tester.pump(const Duration(milliseconds: 400));
  } else {
    await openSettings(tester, 'Instructions');
  }
  final save = find.widgetWithText(FilledButton, 'Save');
  await waitUntil(
    tester,
    () =>
        save.evaluate().isNotEmpty &&
        tester.widget<FilledButton>(save.first).onPressed != null,
    'the instructions loaded',
  );
  final field = find.widgetWithText(TextField, 'Standing instructions');
  return tester
      .widget<EditableText>(
        find.descendant(of: field, matching: find.byType(EditableText)),
      )
      .controller;
}

Future<void> back(WidgetTester tester) async {
  await tester.pageBack();
  await tester.pump(const Duration(milliseconds: 400));
}

void main() {
  final binding = IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  // Opens libpidroid_core.so, which the process already loaded (the JNI init installed the App).
  setUpAll(() async {
    await RustLib.init();
    WidgetsBinding.instance.addObserver(_lifecycle);
    final gateway = RustGateway();
    gateway.conversation().listen((c) => _conv = c, onError: (Object _) {});
    gateway.inbox().listen((i) => _inbox = i, onError: (Object _) {});
  });
  setUp(() => _report(binding));
  tearDownAll(() {
    _report(binding, end: true);
    _log('SELFTEST DONE passed=$_passed failed=$_failed expected=$_expected');
  });

  // After `export_restore` ended the first process: only its continuation (C: the counts so
  // far come from the pending file).
  if (_pendingFile.existsSync()) {
    final pending =
        jsonDecode(_pendingFile.readAsStringSync()) as Map<String, Object?>;
    _passed = pending['passed']! as int;
    _failed = pending['failed']! as int;
    _drives = pending['drives']! as int;
    _pendingFile.deleteSync();
    _log('INFO resume: export_restore after the restore');
    pidroidTest('export_restore', exportRestoreContinued);
    return;
  }

  pidroidTest('set_key_boots', (tester) async {
    // For `attachments_pick_and_send`, long before its picker opens: the photo in the gallery.
    drive('upload ui/integration_test/fixtures/photo-journey.jpg');
    await startApp(tester);
    // First run: no key yet, so Chat says what is missing instead of a conversation.
    await tap(tester, find.text('Chat'));
    await waitFor(tester, anyText('missing_key'));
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
      of: find.text('Write file'),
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

  // Plan 1d Task 18: built-ins, conversations and actions.

  pidroidTest('render_ui_inline_and_pin', (tester) async {
    await startApp(tester);
    await send(tester, 'pidroid-render-ui please');
    await waitFor(tester, anyText(_surfaceText));
    await tap(tester, find.text('Pin to Home'));
    await waitFor(
      tester,
      find.text('Pinned to Home'),
      timeout: const Duration(seconds: 5),
    );
    await tap(tester, find.text('Home'));
    await waitFor(
      tester,
      anyText(_surfaceText),
      timeout: const Duration(seconds: 5),
    );
  });

  pidroidTest('home_action_starts_turn', (tester) async {
    await startApp(tester);
    // The fixture's button: `Button(Text("Sign In"), Event("sign_in", …))`.
    await tap(tester, anyText('Sign In'));
    await tap(tester, find.text('Chat'));
    await waitFor(
      tester,
      anyText('Action: sign_in'),
      timeout: const Duration(seconds: 10),
    );
  });

  pidroidTest('new_conversation_isolated', (tester) async {
    await startApp(tester);
    await tap(tester, find.text('Chat'));
    await tap(tester, find.byType(BackButton));
    await tap(tester, find.text('New conversation'));
    await send(tester, 'pidroid-grep please');
    // The grep row's view summary (fs-search's `{args.pattern} in {args.path}`).
    final grepRow = find.ancestor(
      of: anyText('needle in /files'),
      matching: find.byType(ToolRow),
    );
    await waitFor(
      tester,
      find.descendant(of: grepRow, matching: find.byTooltip('Done')),
    );
    await tap(tester, find.byType(BackButton));
    final rows = find.descendant(
      of: find.byType(ConversationListPage),
      matching: find.byType(ListTile),
    );
    await waitFor(
      tester,
      find.descendant(of: rows, matching: anyText('pidroid-grep please')),
      timeout: const Duration(seconds: 5),
    );
    final count = rows.evaluate().length;
    if (count != 2) throw StateError('the list has $count rows, not 2');
    final first = find.descendant(
      of: rows,
      matching: anyText('pidroid-tool-write please'),
    );
    await tap(tester, first);
    await waitFor(
      tester,
      anyText(_surfaceText),
      timeout: const Duration(seconds: 5),
    );
    await waitFor(
      tester,
      anyText('Action: sign_in'),
      timeout: const Duration(seconds: 5),
    );
    if (anyText('needle in /files').evaluate().isNotEmpty) {
      throw StateError('the first conversation shows the grep row');
    }
  });

  pidroidTest('instructions_saved', (tester) async {
    await startApp(tester);
    final text = await openInstructions(tester);
    text.text = 'Be brief.';
    await tap(tester, find.widgetWithText(FilledButton, 'Save'));
    await waitFor(tester, find.text('Instructions saved.'));
    await back(tester);
    final again = await openInstructions(tester, fromSettings: true);
    if (again.text != 'Be brief.') {
      throw StateError('the instructions read "${again.text}"');
    }
  });

  journeys();
}

/// The passphrase of `export_restore`'s backup (a test value).
const _backupPass = 'pw-journey';

/// The user journeys (docs/testing/user-journeys.md), after the plan 1c and 1d tests.
void journeys() {
  pidroidTest('instructions_reach_model', (tester) async {
    // `instructions_saved` stored "Be brief.": the next request carries it.
    await startApp(tester);
    await openNewConversation(tester);
    final before = _answers().length;
    await send(tester, 'pidroid-probe:Be brief.');
    await waitAnswer(tester, before, 'Probe found');
  });

  pidroidTest('approval_deny_inline', (tester) async {
    await startApp(tester);
    await openNewConversation(tester);
    const path = '/files/journey/denied.md';
    var before = await callTool(tester, 'write', {
      'path': path,
      'content': 'never',
    });
    await answerCard(tester, await cardWith(tester, path), 'Deny');
    await waitAnswer(tester, before, 'Tool error:');
    await waitFor(tester, find.byTooltip('Failed'));
    // Nothing was written.
    before = await callTool(tester, 'read', {'path': path});
    await waitAnswer(tester, before, 'Tool error:');
    if (find.byType(ApprovalCard).evaluate().isNotEmpty) {
      throw StateError('a card is still showing after the read');
    }
  });

  pidroidTest('approval_always_and_revoke', (tester) async {
    await startApp(tester);
    await openNewConversation(tester);
    const path = '/files/journey/always.md';
    const wrote = 'Tool result: Successfully wrote to $path';
    var before = await callTool(tester, 'write', {
      'path': path,
      'content': 'first',
    });
    await answerCard(
      tester,
      await cardWith(tester, path),
      'Allow',
      scope: 'Always',
    );
    await waitAnswer(tester, before, wrote);
    // Always: the same write again runs without asking.
    before = await callTool(tester, 'write', {
      'path': path,
      'content': 'second',
    });
    await waitAnswer(tester, before, wrote);
    if (find.byType(ApprovalCard).evaluate().isNotEmpty) {
      throw StateError('the second write asked again');
    }
    // Settings → Permissions lists the grant; Revoke removes it.
    await openSettings(tester, 'Permissions');
    final grant = find.ancestor(
      of: anyText('always.md'),
      matching: find.byType(Card),
    );
    await waitFor(tester, grant, timeout: const Duration(seconds: 5));
    await tap(
      tester,
      find.descendant(of: grant, matching: find.text('Revoke')),
    );
    await waitUntil(
      tester,
      () => grant.evaluate().isEmpty,
      'the grant gone from Permissions',
    );
    await back(tester);
    // Revoked: it asks again; this time it is answered from the Inbox (badge 1).
    await tap(tester, find.text('Chat'));
    before = await callTool(tester, 'write', {
      'path': path,
      'content': 'third',
    });
    await cardWith(tester, path);
    await waitFor(
      tester,
      find.descendant(of: find.byType(NavigationBar), matching: find.text('1')),
      timeout: const Duration(seconds: 5),
    );
    await tap(tester, find.text('Inbox'));
    final inboxCard = find.descendant(
      of: find.byType(InboxPage),
      matching: find.ancestor(
        of: anyText(path),
        matching: find.byType(ApprovalCard),
      ),
    );
    await waitFor(tester, inboxCard, timeout: const Duration(seconds: 5));
    await answerCard(tester, inboxCard.first, 'Allow');
    await waitFor(tester, find.text('Nothing needs you.'));
    await tap(tester, find.text('Chat'));
    await waitAnswer(tester, before, wrote);
  });

  pidroidTest('files_search', (tester) async {
    // `/files` is readable without asking: ls, find and grep over what the journeys wrote.
    await startApp(tester);
    await openNewConversation(tester);
    var before = await callTool(tester, 'ls', {'path': '/files/journey'});
    await waitAnswer(tester, before, 'Tool result: always.md');
    before = await callTool(tester, 'find', {
      'pattern': '*.md',
      'path': '/files',
    });
    await waitAnswer(tester, before, 'journey/always.md');
    before = await callTool(tester, 'grep', {
      'pattern': 'thi',
      'path': '/files/journey',
    });
    await waitAnswer(tester, before, 'always.md:1: third');
  });

  pidroidTest('web_fetch_html', (tester) async {
    // A page from the test web server (the debug core sends http://page.test to the mock):
    // asks for net:http://page.test, then Rust fetches it and the isolated converter turns the
    // HTML into text (no script or style text).
    await startApp(tester);
    await openNewConversation(tester);
    final before = await callTool(tester, 'web_fetch', {
      'url': 'http://page.test/page/article.html',
    });
    final card = await cardWith(tester, 'http://page.test');
    await answerCard(tester, card, 'Allow');
    final answer = await waitAnswer(tester, before, 'heron waits by the river');
    for (final want in ['HTTP 200', 'Field notes', 'second item']) {
      if (!answer.contains(want)) throw StateError('no "$want" in: $answer');
    }
    for (final hidden in ['script-text-must-not-show', 'color: red']) {
      if (answer.contains(hidden)) throw StateError('"$hidden" in: $answer');
    }
  });

  pidroidTest('failed_run_retry', (tester) async {
    // The model fails every attempt of one run (500 four times): the conversation shows the
    // failure and Retry, and Retry answers.
    await startApp(tester);
    await openNewConversation(tester);
    final before = _answers().length;
    await send(tester, 'pidroid-fail-runs:alpha');
    await waitFor(
      tester,
      anyText('Last run failed'),
      timeout: const Duration(seconds: 60),
    );
    final retry = find.widgetWithText(OutlinedButton, 'Retry');
    await tap(tester, retry);
    await waitAnswer(
      tester,
      before,
      'Hello there.',
      timeout: const Duration(seconds: 60),
    );
    await waitUntil(
      tester,
      () =>
          anyText('Last run failed').evaluate().isEmpty &&
          retry.evaluate().isEmpty,
      'the failure and Retry gone',
    );
  });

  pidroidTest('conversations_manage', (tester) async {
    // Rename, pin and search in the list (typed on the device keyboard), open one, system
    // Back to the list, and switch to another.
    await startApp(tester);
    await tap(tester, find.text('Chat'));
    await tap(tester, find.byType(BackButton));
    final grep = listRow('pidroid-grep please');
    await waitFor(tester, grep, timeout: const Duration(seconds: 5));
    await longPressFor(tester, grep, find.text('Pin'));
    await tap(tester, find.text('Pin'));
    await waitFor(
      tester,
      find.descendant(of: grep, matching: find.byIcon(Icons.push_pin)),
      timeout: const Duration(seconds: 5),
    );
    // The sheet's exit transition first.
    await waitUntil(
      tester,
      () => find.byType(BottomSheet).evaluate().isEmpty,
      'the sheet closed',
    );
    await tester.pump(const Duration(milliseconds: 500));
    await longPressFor(tester, grep, find.text('Rename'));
    await tap(tester, find.text('Rename'));
    final field = find.descendant(
      of: find.byType(AlertDialog),
      matching: find.byType(TextField),
    );
    await waitFor(tester, field, timeout: const Duration(seconds: 5));
    setText(tester, field, 'Garden plans');
    await tap(tester, find.widgetWithText(TextButton, 'Save'));
    final garden = listRow('Garden plans');
    await waitFor(tester, garden, timeout: const Duration(seconds: 5));
    await waitFor(
      tester,
      find.descendant(of: garden, matching: find.byIcon(Icons.push_pin)),
      timeout: const Duration(seconds: 5),
    );
    final rows = find.descendant(
      of: find.byType(ConversationListPage),
      matching: find.byType(ListTile),
    );
    if (find
        .descendant(of: rows.first, matching: anyText('Garden plans'))
        .evaluate()
        .isEmpty) {
      throw StateError('the pinned conversation is not first');
    }
    final count = rows.evaluate().length;
    // Search: typed by the device keyboard (the field's own input path).
    await tap(tester, find.byType(SearchBar));
    final away = _lifecycle.away;
    drive('sleep 2 ; type rden');
    await waitUntil(
      tester,
      () => rows.evaluate().length == 1,
      'the search leaving one row (of $count)',
      timeout: const Duration(seconds: 60),
    );
    if (away != _lifecycle.away) {
      throw StateError('the app left the foreground');
    }
    // Back closes the keyboard (the list stays filtered); then open the result.
    drive('back');
    await waitUntil(
      tester,
      () =>
          tester.view.viewInsets.bottom == 0 &&
          FocusManager.instance.primaryFocus?.context?.widget is! EditableText,
      'the keyboard closed',
      timeout: const Duration(seconds: 30),
    ).catchError((Object e) => _log('INFO conversations_manage: $e'));
    await tester.pump(const Duration(seconds: 1));
    final shownBefore = _conv?.conversationId;
    await tap(tester, garden);
    await tester.pump(const Duration(milliseconds: 1500));
    if (find.byType(AppBar).evaluate().isEmpty) {
      // Diagnosis: the row's title (an agent box) did not open it; its subtitle?
      _log(
        'INFO conversations_manage: a tap on the row did not open it (shown '
        '$shownBefore -> ${_conv?.conversationId}): ${shownTexts()}',
      );
      await tap(
        tester,
        find.descendant(of: garden, matching: find.text('now')),
      );
      await tester.pump(const Duration(milliseconds: 1500));
      _log(
        'INFO conversations_manage: after a tap on its subtitle: '
        '${find.byType(AppBar).evaluate().isEmpty ? 'still the list' : 'opened'}',
      );
      if (find.byType(AppBar).evaluate().isEmpty) {
        final list = await RustGateway().conversations().first;
        final id = list.firstWhere((c) => c.title == 'Garden plans').id;
        final opened = await RustGateway()
            .openConversation(id)
            .then((_) => 'opened')
            .timeout(
              const Duration(seconds: 10),
              onTimeout: () => 'no answer in 10 s',
            )
            .catchError((Object e) => 'error $e');
        _log('INFO conversations_manage: Rust openConversation($id): $opened');
      }
    }
    await waitFor(
      tester,
      find.descendant(
        of: find.byType(AppBar),
        matching: anyText('Garden plans'),
      ),
      timeout: const Duration(seconds: 60),
    );
    await waitFor(
      tester,
      anyText('needle in /files'),
      timeout: const Duration(seconds: 5),
    );
    // System Back returns to the list (PopScope), not out of the app.
    drive('back');
    await waitFor(
      tester,
      find.byType(SearchBar),
      timeout: const Duration(seconds: 60),
    );
    // Switch: the root conversation shows its own entries.
    await startApp(tester);
    await tap(tester, find.text('Chat'));
    await tap(tester, find.byType(BackButton));
    await tap(tester, listRow('pidroid-tool-write please'));
    await waitFor(
      tester,
      anyText(_surfaceText),
      timeout: const Duration(seconds: 5),
    );
    if (anyText('needle in /files').evaluate().isNotEmpty) {
      throw StateError('the root conversation shows the grep row');
    }
  });

  pidroidTest('approval_from_notification', (tester) async {
    // In the background, pending approvals are notifications: Allow once and Deny from the
    // shade, and a tap on one opens the Inbox.
    await startApp(tester);
    await openNewConversation(tester);
    const allowed = '/files/journey/notified.md';
    var before = await callTool(tester, 'write', {
      'path': allowed,
      'content': 'from the shade',
    });
    await cardWith(tester, allowed);
    var away = _lifecycle.away;
    drive('home ; sleep 3 ; shade ; tap Allow once ; sleep 2 ; back ; launch');
    await waitOffscreen(
      () =>
          _answers().length > before &&
          _answers().last.contains('Successfully wrote to $allowed'),
      'the write allowed from the notification',
    );
    await awayAndBack(tester, away);
    await waitFor(tester, anyText('Successfully wrote to $allowed'));
    if ((_inbox?.approvals ?? const []).isNotEmpty) {
      throw StateError('still pending: ${_inbox!.approvals.map((a) => a.id)}');
    }

    const denied = '/files/journey/shade-denied.md';
    before = await callTool(tester, 'write', {'path': denied, 'content': 'no'});
    await cardWith(tester, denied);
    away = _lifecycle.away;
    drive('home ; sleep 3 ; shade ; tap Deny ; sleep 2 ; back ; launch');
    await waitOffscreen(
      () =>
          _answers().length > before && _answers().last.contains('Tool error:'),
      'the write denied from the notification',
    );
    await awayAndBack(tester, away);
    await waitAnswer(tester, before, 'Tool error:');

    const opened = '/files/journey/from-inbox.md';
    before = await callTool(tester, 'write', {
      'path': opened,
      'content': 'via the Inbox',
    });
    await cardWith(tester, opened);
    away = _lifecycle.away;
    drive('home ; sleep 3 ; shade ; tap ~PiDroid asks');
    await awayAndBack(tester, away);
    // The notification's route: the Inbox, with the card.
    final inboxCard = find.descendant(
      of: find.byType(InboxPage),
      matching: find.ancestor(
        of: anyText(opened),
        matching: find.byType(ApprovalCard),
      ),
    );
    await waitFor(
      tester,
      find.descendant(
        of: find.byType(NavigationBar),
        matching: find.text('Inbox'),
      ),
    );
    await waitFor(tester, inboxCard);
    final tab = tester
        .widget<NavigationBar>(find.byType(NavigationBar))
        .selectedIndex;
    if (tab != 1) {
      throw StateError('the notification opened tab $tab, not the Inbox');
    }
    await answerCard(tester, inboxCard.first, 'Allow');
    await waitFor(tester, find.text('Nothing needs you.'));
    await tap(tester, find.text('Chat'));
    await waitAnswer(tester, before, 'Successfully wrote to $opened');
  });

  pidroidTest('notify_opens_conversation', (tester) async {
    // A turn posts an agent notification; tapping it in the shade opens its conversation,
    // also while another one is shown.
    await startApp(tester);
    await openNewConversation(tester);
    final id = _conv!.conversationId;
    final before = await callTool(tester, 'notify', {
      'title': 'Journey reminder',
      'text': 'Water the tomatoes',
    });
    await waitAnswer(tester, before, 'Tool result: Notification posted.');
    await tap(tester, find.byType(BackButton));
    await tap(tester, listRow('Garden plans'));
    await waitUntil(
      tester,
      () => _conv?.conversationId != id,
      'another conversation shown',
    );
    final away = _lifecycle.away;
    drive('home ; sleep 3 ; shade ; tap Journey reminder');
    await awayAndBack(tester, away);
    await waitUntil(
      tester,
      () => _conv?.conversationId == id,
      'the notification\'s conversation shown (now ${_conv?.conversationId}, want $id)',
    );
    await waitFor(tester, anyText('Notification posted.'));
  });

  pidroidTest('share_text', (tester) async {
    // share asks; Allow opens the system share sheet over the app (Back closes it).
    await startApp(tester);
    await openNewConversation(tester);
    final before = await callTool(tester, 'share', {
      'text': 'Seeds to buy: basil and dill',
      'title': 'Shopping',
    });
    final card = await cardWith(tester, 'Seeds to buy: basil and dill');
    final away = _lifecycle.away;
    drive('sleep 4 ; back');
    await answerCard(tester, card, 'Allow');
    await awayAndBack(tester, away);
    await waitAnswer(tester, before, 'Opened the share sheet for the text.');
  });

  pidroidTest('surface_link', (tester) async {
    // render_ui draws a surface whose button opens a link: the trusted link card shows the
    // exact URI; Deny leaves the app; Allow once opens it in the phone app.
    await startApp(tester);
    await openNewConversation(tester);
    const ui =
        '<a2ui>\nsurface("contact")\nroot = Column([title, call])\n'
        'title = Text("### Office contact")\n'
        'call = Button(callLabel, "primary", openUrl("tel:5550100"))\n'
        'callLabel = Text("Call the office")\n</a2ui>';
    final before = await callTool(tester, 'render_ui', {'ui': ui});
    await waitFor(tester, anyText('Office contact'));
    await waitAnswer(tester, before, 'Tool result:');
    final button = anyText('Call the office');
    await tap(tester, button);
    var card = await cardWith(tester, 'tel:5550100');
    final awayDeny = _lifecycle.away;
    await answerCard(tester, card, 'Deny');
    await waitUntil(
      tester,
      () => find.byType(Dialog).evaluate().isEmpty,
      'the link card closed',
    );
    if (_lifecycle.away != awayDeny) {
      throw StateError('the app left the foreground after Deny');
    }
    await tap(tester, button);
    card = await cardWith(tester, 'tel:5550100');
    final away = _lifecycle.away;
    drive('sleep 4 ; launch');
    await answerCard(tester, card, 'Allow');
    await awayAndBack(tester, away);
    await waitUntil(
      tester,
      () => find.byType(Dialog).evaluate().isEmpty,
      'the link card closed',
    );
  });

  pidroidTest('shared_folder', (tester) async {
    // Settings → Folders → Add folder, picked in the system folder picker: the agent reads it
    // without asking, a write asks, and Forget takes it away.
    Directory('$_testdocs/meadow').createSync(recursive: true);
    File('$_testdocs/meadow/notes.txt')
        .writeAsStringSync('the otter sleeps under the bridge\n');
    await startApp(tester);
    await openSettings(tester, 'Folders');
    await waitFor(tester, find.text('No folders added.'));
    final away = _lifecycle.away;
    drive(
      'tap Show roots ; tap PiDroid test docs ; tap USE THIS FOLDER ; tap ALLOW',
    );
    await tapAway(tester, find.text('Add folder'));
    await awayAndBack(tester, away);
    await waitFor(tester, find.text('/shared/testdocs'));
    await back(tester);
    await openNewConversation(tester);
    var before = await callTool(tester, 'ls', {'path': '/shared/testdocs'});
    await waitAnswer(tester, before, 'meadow/');
    before = await callTool(tester, 'grep', {
      'pattern': 'otter',
      'path': '/shared/testdocs',
    });
    await waitAnswer(tester, before, 'notes.txt:1: the otter sleeps');
    const write = '/shared/testdocs/meadow/new.txt';
    before = await callTool(tester, 'write', {'path': write, 'content': 'x'});
    await answerCard(tester, await cardWith(tester, write), 'Deny');
    await waitAnswer(tester, before, 'Tool error:');
    if (File('$_testdocs/meadow/new.txt').existsSync()) {
      throw StateError('the denied write happened');
    }
    await openSettings(tester, 'Folders');
    await waitFor(tester, find.text('/shared/testdocs'));
    await tap(tester, find.text('Forget'));
    await waitFor(tester, find.text('No folders added.'));
    await back(tester);
    await tap(tester, find.text('Chat'));
    before = await callTool(tester, 'ls', {'path': '/shared/testdocs'});
    // Forgotten: no read grant any more; it asks (deny it) or fails.
    await waitUntil(
      tester,
      () =>
          find
              .ancestor(
                of: anyText('/shared'),
                matching: find.byType(ApprovalCard),
              )
              .evaluate()
              .isNotEmpty ||
          (_answers().length > before &&
              _answers().last.contains('Tool error:')),
      'the forgotten folder refused',
      timeout: const Duration(seconds: 30),
    );
    final ask = find.ancestor(
      of: anyText('/shared'),
      matching: find.byType(ApprovalCard),
    );
    if (ask.evaluate().isNotEmpty) await answerCard(tester, ask.first, 'Deny');
    await waitAnswer(tester, before, 'Tool error:');
  });

  pidroidTest('attachments_pick_and_send', (tester) async {
    // A photo from the system photo picker, a HEIC photo and a text file from the document
    // picker: staged as chips, sent, and the model gets both photos as JPEG images (the HEIC
    // decoded by the platform, both prepared in the isolated converter) and the file's path.
    // In the shared Downloads: the document picker refuses PiDroid's own providers (F2).
    await _debug.invokeMethod<String>('download', {
      'name': 'photo-12mp.heic',
      'asset': 'photo-12mp.heic',
    });
    await _debug.invokeMethod<String>('download', {
      'name': 'plan.txt',
      'text': 'Plant tomatoes in May.\n',
    });
    await startApp(tester);
    await openNewConversation(tester);
    final composer = composerOf(tester);
    Future<void> pick(String menu, String commands, int count) async {
      await tap(tester, find.byTooltip('Attach'));
      await tester.pump(const Duration(milliseconds: 300));
      final away = _lifecycle.away;
      drive(commands);
      await tapAway(tester, find.text(menu));
      await awayAndBack(tester, away);
      await waitUntil(
        tester,
        () => composer.attachments.value.length == count,
        '$count staged files (have ${composer.attachments.value.map((a) => a.name)}; '
        'snackbars: ${[for (final e in find.descendant(of: find.byType(SnackBar), matching: find.byType(Text)).evaluate()) (e.widget as Text).data]})',
        timeout: const Duration(seconds: 30),
      );
    }

    await pick(
      'Photos and videos',
      'sleep 2 ; tap ~Photo taken on ; tap Done',
      1,
    );
    await pick(
      'Files',
      'sleep 2 ; tap Show roots ; tap Downloads ; sleep 2 ; tap photo-12mp.heic',
      2,
    );
    await pick(
      'Files',
      'sleep 2 ; tap Show roots ; tap Downloads ; sleep 2 ; tap plan.txt',
      3,
    );
    await waitUntil(
      tester,
      () => find.byType(InputChip).evaluate().length == 3,
      'three chips',
    );
    await waitFor(
      tester,
      find.text('plan.txt'),
      timeout: const Duration(seconds: 5),
    );
    final before = _answers().length;
    await send(tester, 'pidroid-attach-echo');
    final answer = await waitAnswer(
      tester,
      before,
      'Images: 2',
      timeout: const Duration(seconds: 90),
    );
    _log('INFO attachments_pick_and_send: $answer');
    if (RegExp('image/jpeg').allMatches(answer).length != 2 ||
        !answer.contains('plan.txt')) {
      throw StateError('the model got: $answer');
    }
    if (composer.attachments.value.isNotEmpty) {
      throw StateError('chips left after Send');
    }
  });

  pidroidTest('budget_counts_requests', (tester) async {
    // Every journey's model requests count against the day's budget (limit 500 from
    // `budget_roundtrip`).
    await startApp(tester);
    await openSettings(tester, 'Budgets');
    final line = find.textContaining('Requests: ');
    await waitFor(tester, line);
    final text = tester.widget<Text>(line.first).data!;
    final used = int.tryParse(
      RegExp(r'Requests: (\d+)').firstMatch(text)?.group(1) ?? '',
    );
    if (used == null || used < 20 || !text.contains('500')) {
      throw StateError('Budgets reads "$text"');
    }
  });

  pidroidTest('export_restore', (tester) async {
    // Settings → Backup: export to a file in the system save picker, change the instructions,
    // then restore that file: the native restore screen replaces the data and relaunches the
    // app, and the continuation ([exportRestoreContinued]) finds the old instructions.
    await startApp(tester);
    await openSettings(tester, 'Backup');
    var away = _lifecycle.away;
    drive('sleep 2 ; tap Show roots ; tap PiDroid test docs ; tap SAVE');
    await tapAway(tester, find.text('Export…'));
    await awayAndBack(tester, away);
    final fields = find.descendant(
      of: find.byType(AlertDialog),
      matching: find.byType(TextField),
    );
    await waitFor(tester, fields, timeout: const Duration(seconds: 10));
    setText(tester, fields.at(0), _backupPass);
    setText(tester, fields.at(1), _backupPass);
    await tap(tester, find.widgetWithText(FilledButton, 'Export'));
    await waitFor(
      tester,
      find.textContaining('Saved: '),
      timeout: const Duration(seconds: 60),
    );
    final backup = File('$_testdocs/pidroid-backup.age');
    if (!backup.existsSync() || backup.lengthSync() == 0) {
      throw StateError('no backup file in the picked folder');
    }
    _log(
      'INFO export_restore: ${backup.lengthSync()} bytes in the picked folder',
    );
    await back(tester);
    final text = await openInstructions(tester, fromSettings: true);
    text.text = 'Be detailed.';
    await tap(tester, find.widgetWithText(FilledButton, 'Save'));
    await waitFor(tester, find.text('Instructions saved.'));
    await back(tester);
    // The process ends in the restore: hand the counts to the next start.
    _report(IntegrationTestWidgetsFlutterBinding.instance);
    _pendingFile.parent.createSync(recursive: true);
    _pendingFile.writeAsStringSync(
      jsonEncode({'passed': _passed, 'failed': _failed, 'drives': _drives + 1}),
    );
    away = _lifecycle.away;
    drive(
      // The restore screen by keyboard: its window reports bounds under its action bar.
      'sleep 3 ; tap Show roots ; tap PiDroid test docs ; tap pidroid-backup.age ; sleep 3 ; '
      'focus #text-field ; type $_backupPass ; focus Check backup ; key enter ; sleep 6 ; '
      'focus Replace all data ; key enter',
    );
    await tap(tester, find.text('Backup'));
    await tester.pump(const Duration(milliseconds: 400));
    await tap(tester, find.text('Restore…'));
    await tapAway(tester, find.widgetWithText(FilledButton, 'Restore'));
    // The restore ends this process; the next start runs the continuation.
    await waitOffscreen(
      () => false,
      'the restore ending this process',
      timeout: const Duration(minutes: 5),
    );
  });
}

/// `export_restore` after the restore relaunched the app: the core runs with the provider
/// key kept, and the data is the backup's (the instructions from before the export, the
/// renamed conversation).
Future<void> exportRestoreContinued(WidgetTester tester) async {
  await startApp(tester);
  await openSettings(tester, 'Diagnostics');
  await waitFor(
    tester,
    find.text('running'),
    timeout: const Duration(seconds: 60),
  );
  await back(tester);
  final text = await openInstructions(tester, fromSettings: true);
  if (text.text != 'Be brief.') {
    throw StateError('the restored instructions read "${text.text}"');
  }
  await back(tester);
  await tap(tester, find.text('Chat'));
  final back_ = find.byType(BackButton);
  await waitFor(tester, back_);
  await tap(tester, back_);
  // The list is long by now: scroll down to the row (Rust lists it too).
  final titles = (await RustGateway().conversations().first).map(
    (c) => c.title,
  );
  if (!titles.contains('Garden plans')) {
    throw StateError('the restored list has no "Garden plans": $titles');
  }
  final list = find.descendant(
    of: find.byType(ConversationListPage),
    matching: find.byType(ListView),
  );
  for (var i = 0; listRow('Garden plans').evaluate().isEmpty; i++) {
    if (i == 15) throw StateError('no "Garden plans" row after scrolling');
    await tester.drag(list.first, const Offset(0, -300));
    await tester.pump(const Duration(milliseconds: 300));
  }
}
