// The emulator UI test (plan 1c Task 10): the real app on the real core, in the debug build
// (the in-app mock provider answers every turn). Run with `scripts/emulator-selftest.sh ui`,
// which builds this file as the APK's entry point, passes the Home fixture as the define
// `PIDROID_HELLO_SURFACE` (base64 of `fixtures/hello_surface.json`), launches the app and reads
// the `PidroidTest` lines from logcat.
//
// The tests run in order on one data directory (a fresh install): each depends on the ones
// before it. The mock (`core/test-support/src/mock_provider.rs`) scripts a turn by marker:
// `pidroid-tool-write`, `pidroid-render-ui` and `pidroid-grep`, and for the user journeys
// (docs/testing/user-journeys.md) `pidroid-call:<tool> <json>` (any tool call; the answer echoes
// its result), `pidroid-probe:<needle>`, `pidroid-probe-user:<needle>`, `pidroid-attach-echo`
// and `pidroid-fail-runs:<token>`; `pidroid-mcp-count` (the tool calls its `/mcp` answered);
// every other turn answers `Hello there.`. The debug core sends `http://mcp.test` to the mock,
// whose `/mcp` is a test MCP server (J32–J33).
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
import 'dart:typed_data';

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
import 'package:pidroid/conversation/conversation_page.dart';
import 'package:pidroid/conversation/inline_surface.dart';
import 'package:pidroid/conversation/model_picker.dart';
import 'package:pidroid/conversation/tool_row.dart';
import 'package:pidroid/gateway/gateway.dart';
import 'package:pidroid/gateway/rust_gateway.dart';
import 'package:pidroid/home/home_page.dart';
import 'package:pidroid/host.dart';
import 'package:pidroid/inbox/inbox_page.dart';
import 'package:pidroid/settings/grants_page.dart';
import 'package:pidroid/settings/package_review_page.dart';
import 'package:pidroid/settings/providers_page.dart';
import 'package:pidroid/settings/settings_page.dart';
import 'package:pidroid/settings/skill_review_page.dart';
import 'package:pidroid/settings/skills_page.dart';
import 'package:pidroid/shell.dart';
import 'package:pidroid/shell_drawer.dart';
import 'package:pidroid/src/rust/frb_generated.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/approval_card.dart';
import 'package:pidroid/trusted/extension_card.dart';
import 'package:pidroid/trusted/skill_card.dart';

import 'live_binding.dart';

/// Base64 of `integration_test/fixtures/hello_surface.json`, set by the `ui` suite's build.
const _helloSurfaceB64 = String.fromEnvironment('PIDROID_HELLO_SURFACE');

const _expected = 53;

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
  try {
    await waitUntil(
      tester,
      () => _answers().length > before && _answers().last.contains(text),
      'an answer holding "$text"',
      timeout: timeout,
    );
  } on TimeoutException catch (e) {
    // The answers at the timeout (a message built before the wait would always show none).
    throw TimeoutException(
      '${e.message} (answers now: ${_answers().skip(before).toList()})',
      e.duration,
    );
  }
  await waitFor(tester, anyText(text), timeout: const Duration(seconds: 5));
  return _answers().last;
}

/// Waits until the shown conversation has more than [before] answers and its newest tool call
/// failed (the runtime's error result), then until the UI shows a `Failed` row. Not the
/// answer's text: the mock model says `Tool error:` only on a wire that flags a tool error
/// (Anthropic's `is_error`); openai-completions, the journey rows' API, carries no such flag,
/// so its answer reads `Tool result:` for a failure too.
Future<void> waitToolFailed(
  WidgetTester tester,
  int before, {
  Duration timeout = const Duration(seconds: 30),
}) async {
  bool failed() {
    final tools = [
      for (final i in _conv?.items ?? const <UiItem>[])
        if (i.tool != null) i.tool!,
    ];
    return tools.isNotEmpty && tools.last.done && tools.last.isError;
  }

  try {
    await waitUntil(
      tester,
      () => _answers().length > before && failed(),
      'an answer after a failed tool call',
      timeout: timeout,
    );
  } on TimeoutException catch (e) {
    throw TimeoutException(
      '${e.message} (answers now: ${_answers().skip(before).toList()})',
      e.duration,
    );
  }
  await waitFor(
    tester,
    find.byTooltip('Failed'),
    timeout: const Duration(seconds: 5),
  );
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

/// Waits for the newest answer to hold [text] (after [before] answers), failing if an
/// approval card shows meanwhile.
Future<void> answerWithoutCard(
  WidgetTester tester,
  int before,
  String text,
) async {
  var asked = false;
  await waitUntil(
    tester,
    () {
      if (find.byType(ApprovalCard).evaluate().isNotEmpty) asked = true;
      return asked ||
          (_answers().length > before && _answers().last.contains(text));
    },
    'an answer holding "$text"',
    timeout: const Duration(seconds: 30),
  );
  if (asked) throw StateError('an approval card showed before "$text"');
}

/// The conversation `surface_checkbox_toggles` made (`drawer_navigation` opens it again).
String? _checkboxConversation;

/// [finder] inside the open bottom sheet (the model picker).
Finder inSheet(Finder finder) =>
    find.descendant(of: find.byType(BottomSheet), matching: finder);

/// Taps the chat's stats line (or its `Choose model` chip, before the agent is reported):
/// the model picker opens.
Future<void> openModelPicker(WidgetTester tester) async {
  await waitFor(tester, find.byType(ChatStatsLine));
  final chip = find.widgetWithText(ActionChip, 'Choose model');
  await tap(
    tester,
    chip.evaluate().isNotEmpty
        ? chip
        : find.descendant(
            of: find.byType(ChatStatsLine),
            matching: find.byType(InkWell),
          ),
  );
  await waitFor(tester, inSheet(find.text('Choose model')));
}

/// In the open model sheet: searches for [model]'s id, picks its row (the row of its
/// provider: a row is (provider, model id), plan 2g Task 14), then [level], each once the
/// sheet takes picks (a pick being applied disables them).
Future<void> pickModel(WidgetTester tester, UiModel model, String level) async {
  await waitFor(tester, inSheet(find.byType(RadioListTile<ModelKey>)));
  // The search field filters from its controller, so setting its text is enough.
  setText(tester, inSheet(find.byType(TextField)), model.id);
  await tester.pump();
  final tile = inSheet(
    find.byWidgetPredicate(
      (w) =>
          w is RadioListTile<ModelKey> &&
          w.value == (provider: model.provider, id: model.id),
    ),
  );
  await waitFor(tester, tile);
  await tap(tester, tile);
  final chip = inSheet(find.widgetWithText(ChoiceChip, level));
  bool enabled() =>
      chip.evaluate().isNotEmpty &&
      tester.widget<ChoiceChip>(chip.first).onSelected != null;
  await waitUntil(tester, enabled, 'the $level chip enabled');
  await tap(tester, chip);
  await waitUntil(
    tester,
    () => enabled() && tester.widget<ChoiceChip>(chip.first).selected,
    'the $level chip picked',
  );
}

/// The listed models of journey row **A** (C21: no provider is special), in catalog order;
/// at least [count] of them.
Future<List<UiModel>> aModels({int count = 2}) async {
  final g = RustGateway();
  final a = (await journeyRows(g)).a;
  final models = [
    for (final m in await g.models())
      if (m.provider == a.id) m,
  ];
  if (models.length < count) {
    throw StateError('${a.id} lists ${models.length} models; need $count');
  }
  return models;
}

/// The stats line's provider badge reading [name] (Rust text, outside the frame).
Finder statsBadge(String name) =>
    find.descendant(of: find.byType(ChatStatsLine), matching: find.text(name));

/// Closes the open (dismissible) sheet with a tap on its barrier.
Future<void> closeSheet(WidgetTester tester) async {
  await tester.tapAt(
    Offset(
      tester.view.physicalSize.width / tester.view.devicePixelRatio / 2,
      40,
    ),
  );
  await waitUntil(
    tester,
    () => find.byType(BottomSheet).evaluate().isEmpty,
    'the sheet closed',
  );
}

/// Closes the required model picker with its `Cancel` (a required sheet has no barrier tap or
/// drag: `model_picker.dart` `_showSheet`), then waits out the refusal's snackbar, which
/// otherwise covers the composer's Send.
Future<void> cancelRequiredPicker(WidgetTester tester) async {
  await tap(tester, inSheet(find.widgetWithText(TextButton, 'Cancel')));
  await waitUntil(
    tester,
    () => find.byType(BottomSheet).evaluate().isEmpty,
    'the required picker closed',
  );
  await snackbarGone(tester);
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

/// Taps [label] (`Allow`, `Allow once`, `Allow page`, `Allow site`, `Allow site and
/// subdomains`, `Deny`) on [card], after choosing [scope] (`Once`, `1 hour`, `Always`) when
/// given: the card's one duration applies to whichever Allow is tapped, so it is picked first.
/// The Allow buttons are [FilledButton]s (`FilledButton.tonal` too), Deny an [OutlinedButton].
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
        label.startsWith('Allow') ? FilledButton : OutlinedButton,
        label,
      ),
    ),
  );
}

/// [finder] inside the open drawer.
Finder inDrawer(Finder finder) =>
    find.descendant(of: find.byType(ShellDrawer), matching: finder);

/// Opens the shell's drawer (the app bar's hamburger) and lets it settle.
Future<void> openDrawer(WidgetTester tester) async {
  await tap(tester, find.byTooltip('Open navigation menu'));
  await waitFor(
    tester,
    find.byType(ShellDrawer),
    timeout: const Duration(seconds: 5),
  );
  await tester.pump(const Duration(milliseconds: 400)); // the slide-in
}

/// Waits until the drawer has closed (it builds nothing then).
Future<void> drawerClosed(WidgetTester tester) => waitUntil(
  tester,
  () => find.byType(ShellDrawer).evaluate().isEmpty,
  'the drawer closed',
);

/// Opens the drawer (tooltip `Open navigation menu`) and taps [destination] (`Home`, `Inbox`,
/// `Chat`, `Settings`) in it.
Future<void> goTo(WidgetTester tester, String destination) async {
  await openDrawer(tester);
  await tap(tester, inDrawer(find.text(destination)));
  await drawerClosed(tester);
}

/// The app bar's title shows [title].
Finder appBarTitle(String title) =>
    find.descendant(of: find.byType(AppBar), matching: anyText(title));

/// The approvals badge on the app bar's hamburger, showing [count].
Finder drawerBadge(String count) => find.descendant(
  of: find.ancestor(
    of: find.byType(DrawerButton),
    matching: find.byType(Badge),
  ),
  matching: find.text(count),
);

/// A new conversation from the drawer's `New conversation`, shown.
Future<void> openNewConversation(WidgetTester tester) async {
  await openDrawer(tester);
  final before = _conv?.conversationId;
  await tap(tester, inDrawer(find.text('New conversation')));
  await waitUntil(
    tester,
    () =>
        _conv != null &&
        _conv!.conversationId != before &&
        _conv!.items.isEmpty,
    'the new conversation shown',
  );
  await drawerClosed(tester);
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

/// The open drawer's row titled [title], scrolled into view (the drawer's list builds only the
/// rows on screen). [exact]: the title is [title], not only holds it.
Future<Finder> drawerRow(
  WidgetTester tester,
  String title, {
  bool exact = false,
}) async {
  final row = listRow(title, exact: exact);
  await scrollTo(tester, row, find.byType(ShellDrawer));
  return row;
}

/// Scrolls the first scrollable in [within] forward from its start until [finder] is built (a
/// lazy list builds only what is on screen). A list an earlier step left scrolled (`tap`'s
/// `ensureVisible` puts the tapped row at the top) goes back to its start first, so a row above
/// the screen is found too.
Future<void> scrollTo(WidgetTester tester, Finder finder, Finder within) async {
  final list = find
      .descendant(of: within, matching: find.byType(Scrollable))
      .first;
  if (finder.evaluate().isEmpty) {
    final position = tester.state<ScrollableState>(list).position;
    if (position.pixels > position.minScrollExtent) {
      position.jumpTo(position.minScrollExtent);
      await tester.pump();
    }
  }
  for (var i = 0; finder.evaluate().isEmpty; i++) {
    if (i == 40) throw StateError('not found after scrolling: $finder');
    await tester.drag(list, const Offset(0, -200));
    await tester.pump(const Duration(milliseconds: 200));
  }
  await tester.ensureVisible(finder.first);
  await tester.pump();
}

/// The composer's lifted state (text and staged files).
ComposerState composerOf(WidgetTester tester) =>
    tester.widget<Composer>(find.byType(Composer)).state;

/// A conversation list row whose title holds [title] (is [title], when [exact]).
Finder listRow(String title, {bool exact = false}) => find.ancestor(
  of: find.descendant(
    of: find.byType(ConversationTitle),
    matching: exact ? find.text(title) : anyText(title),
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

/// In Settings → MCP servers: **Add server**, fills the sheet ([token] when given, `On my
/// local network` on) and saves; the sheet closes.
Future<void> addMcpServer(
  WidgetTester tester,
  String name,
  String url, {
  String? token,
}) async {
  await tap(tester, find.widgetWithText(FloatingActionButton, 'Add server'));
  await waitFor(tester, inSheet(find.text('Add MCP server')));
  setText(tester, inSheet(find.widgetWithText(TextField, 'Name')), name);
  setText(tester, inSheet(find.widgetWithText(TextField, 'Server URL')), url);
  if (token != null) {
    setText(
      tester,
      inSheet(find.widgetWithText(TextField, 'Token (optional)')),
      token,
    );
  }
  final local = inSheet(
    find.widgetWithText(SwitchListTile, 'On my local network'),
  );
  await tap(tester, local);
  await waitUntil(
    tester,
    () => tester.widget<SwitchListTile>(local.first).value,
    'On my local network on',
  );
  await tap(tester, inSheet(find.widgetWithText(FilledButton, 'Save')));
  await waitUntil(
    tester,
    () => find.byType(BottomSheet).evaluate().isEmpty,
    'the MCP server sheet closed',
    timeout: const Duration(seconds: 10),
  );
}

/// Waits until the route transitions have ended (one Back button on screen: the pushed route
/// has covered the one below it), then goes back and waits for that transition to end too.
/// Settings, a section and an MCP server's view each have a Back button, so a Back during a
/// transition finds two.
Future<void> settledBack(WidgetTester tester) async {
  final backs = find.byTooltip('Back');
  await waitUntil(
    tester,
    () => backs.evaluate().length == 1,
    'one Back button on screen (found ${backs.evaluate().length})',
  );
  final before = tester.allWidgets.whereType<AppBar>().length;
  await back(tester);
  await waitUntil(
    tester,
    () =>
        backs.evaluate().length <= 1 &&
        tester.allWidgets.whereType<AppBar>().length < before,
    'the Back transition ended',
  );
}

/// The tile of MCP server [name] in Settings → MCP servers.
Finder mcpTile(String name) =>
    find.ancestor(of: find.text(name), matching: find.byType(Card));

/// Taps Allow on an MCP tool's [card] for this call only: `Allow once` on a local-network card
/// (it has no duration), else `Once`, then `Allow`.
Future<void> allowOnce(WidgetTester tester, Finder card) async {
  final once = find.descendant(
    of: card,
    matching: find.widgetWithText(FilledButton, 'Allow once'),
  );
  if (once.evaluate().isNotEmpty) {
    await tap(tester, once);
  } else {
    await answerCard(tester, card, 'Allow', scope: 'Once');
  }
}

/// Opens a Settings section from the drawer's Settings.
Future<void> openSettings(WidgetTester tester, String section) async {
  await goTo(tester, 'Settings');
  // The list builds only the rows on screen (the default model rows push the last ones down).
  await waitFor(tester, find.byType(SettingsPage));
  await scrollTo(tester, find.text(section), find.byType(SettingsPage));
  await tap(tester, find.text(section));
  await tester.pump(const Duration(milliseconds: 400)); // the route transition
}

/// Revokes every grant for `http://page.test` in Settings → Permissions (the earlier
/// journeys may leave page and site grants there), then returns to Settings.
Future<void> revokePageTestGrants(WidgetTester tester) async {
  await openSettings(tester, 'Permissions');
  final page = find.byType(GrantsPage);
  final grants = find.descendant(
    of: page,
    matching: find.ancestor(
      of: anyText('page.test'),
      matching: find.byType(Card),
    ),
  );
  // Loaded: a grant card, or the empty list's line.
  await waitUntil(
    tester,
    () =>
        find
            .descendant(of: page, matching: find.byType(Card))
            .evaluate()
            .isNotEmpty ||
        find.text('No permissions granted.').evaluate().isNotEmpty,
    'the permissions listed',
  );
  for (var i = 0; grants.evaluate().isNotEmpty; i++) {
    if (i == 5) throw StateError('page.test grants left after 5 revokes');
    final n = grants.evaluate().length;
    await tap(
      tester,
      find.descendant(of: grants.first, matching: find.text('Revoke')),
    );
    await waitUntil(
      tester,
      () => grants.evaluate().length < n,
      'a page.test grant revoked',
    );
  }
  await back(tester);
}

/// [text] as an A2UI Express string literal (`\\`, `\"` and `\n` escaped).
String expressString(String text) =>
    '"${text.replaceAll('\\', r'\\').replaceAll('"', r'\"').replaceAll('\n', r'\n')}"';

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

/// A zip archive of [files] (name → bytes), stored without compression: what J29 imports,
/// built here rather than kept as a binary fixture.
List<int> storedZip(Map<String, List<int>> files) {
  final out = BytesBuilder();
  final central = BytesBuilder();
  void u16(BytesBuilder b, int v) => b.add([v & 0xff, (v >> 8) & 0xff]);
  void u32(BytesBuilder b, int v) =>
      b.add([v & 0xff, (v >> 8) & 0xff, (v >> 16) & 0xff, (v >> 24) & 0xff]);
  int crc32(List<int> data) {
    var crc = 0xffffffff;
    for (final byte in data) {
      crc ^= byte;
      for (var k = 0; k < 8; k++) {
        crc = (crc & 1) != 0 ? (crc >> 1) ^ 0xedb88320 : crc >> 1;
      }
    }
    return crc ^ 0xffffffff;
  }

  files.forEach((name, data) {
    final n = utf8.encode(name);
    final crc = crc32(data);
    final offset = out.length;
    // Local file header (APPNOTE 4.3.7): version 2.0, UTF-8 names, stored, 1980-01-01.
    for (final (b, isCentral) in [(out, false), (central, true)]) {
      u32(b, isCentral ? 0x02014b50 : 0x04034b50);
      if (isCentral) u16(b, 20);
      for (final v in [20, 0x0800, 0, 0, 0x21]) {
        u16(b, v);
      }
      for (final v in [crc, data.length, data.length]) {
        u32(b, v);
      }
      u16(b, n.length);
      u16(b, 0);
      if (isCentral) {
        for (final v in [0, 0, 0]) {
          u16(b, v);
        }
        u32(b, 0);
        u32(b, offset);
      }
      b.add(n);
      if (!isCentral) b.add(data);
    }
  });
  final cd = central.toBytes();
  final cdOffset = out.length;
  out.add(cd);
  u32(out, 0x06054b50);
  for (final v in [0, 0, files.length, files.length]) {
    u16(out, v);
  }
  u32(out, cd.length);
  u32(out, cdOffset);
  u16(out, 0);
  return out.toBytes();
}

/// A gzipped ustar archive of [files] (name → bytes, regular files only, mode 0644): what J36
/// imports as a Pi package (the caller supplies npm's `package/` prefix). POSIX.1-1988 ustar:
/// 512-byte headers, octal fields, the checksum summed with its own field as spaces, data
/// padded to 512 bytes, two zero blocks at the end.
List<int> storedTgz(Map<String, List<int>> files) {
  final out = BytesBuilder();
  void pad(int n) => out.add(List.filled((512 - n % 512) % 512, 0));
  files.forEach((name, data) {
    final header = Uint8List(512);
    void field(int at, int len, List<int> bytes) =>
        header.setRange(at, at + bytes.length.clamp(0, len), bytes);
    String octal(int v, int digits) => v.toRadixString(8).padLeft(digits, '0');
    final n = utf8.encode(name);
    if (n.length > 100) throw ArgumentError('tar name over 100 bytes: $name');
    field(0, 100, n);
    field(100, 8, ascii.encode('${octal(0x1a4, 7)}\x00')); // 0644
    field(108, 8, ascii.encode('${octal(0, 7)}\x00')); // uid
    field(116, 8, ascii.encode('${octal(0, 7)}\x00')); // gid
    field(124, 12, ascii.encode('${octal(data.length, 11)}\x00'));
    field(136, 12, ascii.encode('${octal(0, 11)}\x00')); // mtime
    field(148, 8, List.filled(8, 0x20)); // checksum, as spaces while summed
    header[156] = 0x30; // '0': a regular file
    field(257, 6, ascii.encode('ustar\x00'));
    field(263, 2, ascii.encode('00'));
    final sum = header.fold<int>(0, (a, b) => a + b);
    field(148, 8, ascii.encode('${octal(sum, 6)}\x00 '));
    out
      ..add(header)
      ..add(data);
    pad(data.length);
  });
  out.add(Uint8List(1024));
  return gzip.encode(out.toBytes());
}

/// Moves the first [Scrollable] in [within] down until [finder] is built, then shows it. By
/// the scroll position, not a drag: the drag could land on a nested capped frame.
Future<void> jumpTo(WidgetTester tester, Finder finder, Finder within) async {
  final list = find
      .descendant(of: within, matching: find.byType(Scrollable))
      .first;
  for (var i = 0; finder.evaluate().isEmpty; i++) {
    final position = tester.state<ScrollableState>(list).position;
    if (i == 40 || position.pixels >= position.maxScrollExtent) {
      throw StateError('not found after scrolling: $finder');
    }
    position.jumpTo(
      (position.pixels + 300).clamp(0, position.maxScrollExtent).toDouble(),
    );
    await tester.pump(const Duration(milliseconds: 200));
  }
  await tester.ensureVisible(finder.first);
  await tester.pump();
}

/// In Settings → Skills: scrolls down until the row of skill [key] is built (the list builds
/// only the rows on screen, and a new row comes with the next watch event), then waits for
/// its chip [chip]. Returns the row.
Future<Finder> skillRowWithChip(
  WidgetTester tester,
  String key,
  String chip,
) async {
  final row = find.byKey(ValueKey('skill:$key'));
  final list = find
      .descendant(
        of: find.byType(SkillsPage),
        matching: find.byType(Scrollable),
      )
      .first;
  final end = DateTime.now().add(const Duration(seconds: 30));
  while (row.evaluate().isEmpty) {
    if (DateTime.now().isAfter(end)) {
      throw TimeoutException('no row $key (showing: ${shownTexts()})');
    }
    await tester.drag(list, const Offset(0, -200));
    await tester.pump(const Duration(milliseconds: 300));
  }
  await tester.ensureVisible(row.first);
  await tester.pump();
  await waitFor(
    tester,
    find.descendant(of: row, matching: find.widgetWithText(Chip, chip)),
    timeout: const Duration(seconds: 30),
  );
  return row;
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

/// The journey rows **A** and **B** (plan 2g Decision 12, spec C21): built-in ids from the
/// defines `PIDROID_JOURNEY_A` / `PIDROID_JOURNEY_B` (default `ant-ling` and `baseten`, the first
/// two shipped rows that are not Anthropic, rulings Task 1 decision 7); a row the table does not
/// ship falls back to the next built-in in table order, Anthropic last. `b` is null when fewer
/// than two built-ins ship; J37–J39 then fail ([journeyB]).
Future<({UiProvider a, UiProvider? b})> journeyRows(Gateway g) async {
  final builtins = [
    for (final p in await g.providers())
      if (p.kind == 'builtin') p,
  ];
  final ordered = [
    for (final id in [_journeyA, _journeyB])
      ...builtins.where((p) => p.id == id),
    ...builtins.where((p) => p.id != 'anthropic'),
    ...builtins.where((p) => p.id == 'anthropic'),
  ];
  final a = ordered.firstOrNull;
  if (a == null) throw StateError('no built-in provider ships');
  final b = ordered.where((p) => p.id != a.id).firstOrNull;
  return (a: a, b: b);
}

/// The listed models of provider [provider] (a pi-ai id), in catalog order, once there are
/// any: a key or provider just saved reaches the runtime's list a moment later.
Future<List<UiModel>> listedModels(WidgetTester tester, String provider) async {
  final end = DateTime.now().add(const Duration(seconds: 20));
  while (true) {
    final models = [
      for (final m in await RustGateway().models())
        if (m.provider == provider) m,
    ];
    if (models.isNotEmpty) return models;
    if (DateTime.now().isAfter(end)) {
      throw TimeoutException('no model of $provider is listed');
    }
    await tester.pump(const Duration(milliseconds: 200));
  }
}

/// Waits until no snackbar shows: one over the bottom of a page takes the taps meant for what
/// is under it (`set_key_boots`, seen on the emulator 2026-12-06).
Future<void> snackbarGone(WidgetTester tester) => waitUntil(
  tester,
  () => find.byType(SnackBar).evaluate().isEmpty,
  'the snackbar gone',
  timeout: const Duration(seconds: 10),
);

/// Settings → Budgets' request count for today and its whole line (`Requests: <n> / <limit>`);
/// returns to Settings.
Future<({int used, String line})> budgetRequests(WidgetTester tester) async {
  await openSettings(tester, 'Budgets');
  final line = find.textContaining('Requests: ');
  await waitFor(tester, line);
  final text = tester.widget<Text>(line.first).data!;
  final used = int.tryParse(
    RegExp(r'Requests: (\d+)').firstMatch(text)?.group(1) ?? '',
  );
  if (used == null) throw StateError('Budgets reads "$text"');
  await settledBack(tester);
  return (used: used, line: text);
}

/// The switch titled [title] (on the page shown) set to [on].
Future<void> setSwitch(WidgetTester tester, String title, bool on) async {
  final tile = find.widgetWithText(SwitchListTile, title);
  await waitFor(tester, tile, timeout: const Duration(seconds: 5));
  if (tester.widget<SwitchListTile>(tile.first).value == on) return;
  await tap(tester, tile);
  await waitUntil(
    tester,
    () => tester.widget<SwitchListTile>(tile.first).value == on,
    '$title ${on ? 'on' : 'off'}',
  );
}

/// In Settings → Providers: opens the row named [name] (built-in or custom) and waits for its
/// page.
Future<void> openProvider(WidgetTester tester, String name) async {
  final providers = find.byType(ProvidersPage);
  final row = find.descendant(
    of: providers,
    matching: find.widgetWithText(ListTile, name),
  );
  await waitFor(tester, providers, timeout: const Duration(seconds: 5));
  await snackbarGone(tester);
  await scrollTo(tester, row, providers);
  await tap(tester, row);
  await waitFor(tester, appBarTitle(name), timeout: const Duration(seconds: 5));
}

/// On a built-in provider's page: **Remove key**, then **Remove** in the dialog.
Future<void> removeBuiltinKey(WidgetTester tester) async {
  await tap(tester, find.widgetWithText(OutlinedButton, 'Remove key'));
  await tap(
    tester,
    find.descendant(
      of: find.byType(AlertDialog),
      matching: find.widgetWithText(FilledButton, 'Remove'),
    ),
  );
  await waitFor(tester, find.text('Key removed.'));
}

/// On a custom provider's page: **Delete provider**, then **Delete** in the dialog; the page
/// closes.
Future<void> deleteCustomProvider(WidgetTester tester) async {
  await tap(tester, find.widgetWithText(OutlinedButton, 'Delete provider'));
  await tap(
    tester,
    find.descendant(
      of: find.byType(AlertDialog),
      matching: find.widgetWithText(FilledButton, 'Delete'),
    ),
  );
  await waitFor(tester, find.text('Provider deleted.'));
  await waitFor(
    tester,
    find.byType(ProvidersPage),
    timeout: const Duration(seconds: 5),
  );
}

/// In Settings → Providers: **Add custom provider**, then the empty page's [name] and [url].
Future<void> startCustomProvider(
  WidgetTester tester,
  String name,
  String url,
) async {
  final add = find.text('Add custom provider');
  await snackbarGone(tester);
  await scrollTo(tester, add, find.byType(ProvidersPage));
  await tap(tester, add);
  final nameField = find.widgetWithText(TextField, 'Name');
  await waitFor(tester, nameField, timeout: const Duration(seconds: 5));
  setText(tester, nameField, name);
  setText(tester, find.widgetWithText(TextField, 'Base URL'), url);
}

/// On a custom provider's page: **Add model**, the id [id], **Add**. The dialog enables Add
/// from the field's `onChanged`, which setting the text alone does not call.
Future<void> addModelId(WidgetTester tester, String id) async {
  await tap(tester, find.widgetWithText(TextButton, 'Add model'));
  final field = find.widgetWithText(TextField, 'Model id');
  await waitFor(tester, field, timeout: const Duration(seconds: 5));
  setText(tester, field, id);
  tester.widget<TextField>(field).onChanged!(id);
  await tester.pump();
  await tap(
    tester,
    find.descendant(
      of: find.byType(AlertDialog),
      matching: find.widgetWithText(FilledButton, 'Add'),
    ),
  );
  await waitUntil(
    tester,
    () => find.byType(AlertDialog).evaluate().isEmpty,
    'the model form closed',
  );
}

/// On a custom provider's page: **Save**, then `Provider saved.`.
Future<void> saveProvider(WidgetTester tester) async {
  await tap(tester, find.widgetWithText(FilledButton, 'Save'));
  await waitFor(tester, find.text('Provider saved.'));
}

/// On a saved custom provider's page: **Fetch models**; the sheet lists the mock's `lan-a`
/// and `lan-b` and `1 more not shown: id not supported` (its `bad id`); ticks [tick], then
/// `Add <n>`: `Added <n> models.`.
Future<void> fetchModels(WidgetTester tester, List<String> tick) async {
  await tap(tester, find.widgetWithText(TextButton, 'Fetch models'));
  for (final id in ['lan-a', 'lan-b']) {
    await waitFor(tester, inSheet(find.text(id)));
  }
  await waitFor(
    tester,
    inSheet(find.text('1 more not shown: id not supported')),
    timeout: const Duration(seconds: 5),
  );
  for (final id in tick) {
    final box = inSheet(find.byKey(ValueKey('fetched:$id')));
    await tap(tester, box);
    await waitUntil(
      tester,
      () => tester.widget<CheckboxListTile>(box.first).value == true,
      '$id ticked',
    );
  }
  await tap(
    tester,
    inSheet(find.widgetWithText(FilledButton, 'Add ${tick.length}')),
  );
  await waitFor(tester, find.text('Added ${modelsText(tick.length)}.'));
  await waitUntil(
    tester,
    () => find.byType(BottomSheet).evaluate().isEmpty,
    'the fetch sheet closed',
  );
}

/// In Settings → Providers: adds custom provider [name] at the mock (`http://llm.test/v1`), On
/// my local network on, with [key] (`Takes a key` on) or none, and [models] typed in before
/// the first Save; then, when [fetch], Fetch models with `lan-a` and `lan-b` ticked. Ends on the
/// provider's page.
Future<void> addCustomProvider(
  WidgetTester tester,
  String name, {
  String? key,
  List<String> models = const [],
  bool fetch = false,
}) async {
  await startCustomProvider(tester, name, 'http://llm.test/v1');
  await setSwitch(tester, 'On my local network', true);
  await setSwitch(tester, 'Takes a key', key != null);
  if (key != null) {
    setText(tester, find.widgetWithText(TextField, 'API key'), key);
  }
  for (final id in models) {
    await addModelId(tester, id);
  }
  await saveProvider(tester);
  if (fetch) await fetchModels(tester, ['lan-a', 'lan-b']);
}

/// Fails if [within] shows any of [names] as a text of its own (C21: J41's built-in names).
void showsNoName(Finder within, Iterable<String> names, String where) {
  final shown = [
    for (final n in names)
      if (find
          .descendant(of: within, matching: find.text(n))
          .evaluate()
          .isNotEmpty)
        n,
  ];
  if (shown.isNotEmpty) throw StateError('$where shows $shown');
}

/// Journey row **B**. J37–J39 need two shipped built-ins: a custom stand-in would hold the
/// mock's origin J38's `lan` needs (C3), and keyless it would never reach J39's no-key picker.
Future<UiProvider> journeyB() async {
  final b = (await journeyRows(RustGateway())).b;
  if (b == null) {
    throw StateError('J37–J39 need two shipped built-ins (PIDROID_JOURNEY_B)');
  }
  return b;
}

/// The conversation `provider_second_builtin` (J37) made (`provider_no_fallback` opens it
/// again).
String? _j37Conversation;

/// The conversations `sign_in_openrouter` (J42) and `sign_in_chatgpt` (J43) made (J44 and J45
/// open them again).
String? _j42Conversation;
String? _j43Conversation;

/// A mock OAuth server arm (`mockArmOAuth`, a test-hooks op): see `jni/debug.rs`.
Future<void> mockArmOAuth(String arm, {int? expiresIn}) async {
  final out = await _debug.invokeMethod<String>('debugCall', {
    'op': 'mockArmOAuth',
    'args': jsonEncode({'arm': arm, 'expiresIn': ?expiresIn}),
  });
  if (out == null || out.contains('"error"')) {
    throw StateError('mockArmOAuth $arm: $out');
  }
}

/// Opens the conversation [id], titled [title] by its first message, from the drawer.
Future<void> openConversationById(
  WidgetTester tester,
  String id,
  String title,
) async {
  await openDrawer(tester);
  await tap(tester, await drawerRow(tester, title, exact: true));
  await waitUntil(tester, () => _conv?.conversationId == id, '"$title" shown');
  await drawerClosed(tester);
}

/// On a provider's page: `Sign in with ChatGPT` through the browser (the mock's `Allow`, the
/// listener's success page, `Return to PiDroid`), then `Signed in to <name>.` and the method's
/// status `Signed in`. Frames are pumped by time while the waiting sheet shows. J42 shows why
/// the links are pressed, not tapped.
Future<void> signInWithChatGpt(WidgetTester tester, String name) async {
  final away = _lifecycle.away;
  drive(
    'press Allow ; expect PiDroid is signed in to $name. You can close this tab. ; '
    'press Return to PiDroid',
  );
  await tapAway(tester, find.widgetWithText(ListTile, 'Sign in with ChatGPT'));
  await awayAndBack(tester, away, timeout: const Duration(seconds: 180));
  await waitFor(
    tester,
    find.text('Signed in to $name.'),
    timeout: const Duration(seconds: 30),
  );
  await waitFor(
    tester,
    find.descendant(
      of: find.widgetWithText(ListTile, 'Sign in with ChatGPT'),
      matching: find.text('Signed in'),
    ),
  );
  await snackbarGone(tester);
}

const _journeyA = String.fromEnvironment(
  'PIDROID_JOURNEY_A',
  defaultValue: 'ant-ling',
);
const _journeyB = String.fromEnvironment(
  'PIDROID_JOURNEY_B',
  defaultValue: 'baseten',
);

void main() {
  final binding = IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  configureLiveBinding(binding);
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
    // J1. For `attachments_pick_and_send`, long before its picker opens: the photo in the
    // gallery.
    drive('upload ui/integration_test/fixtures/photo-journey.jpg');
    await startApp(tester);
    // First run: no provider yet, so Chat says what is missing instead of a conversation.
    await goTo(tester, 'Chat');
    await waitFor(tester, anyText('missing_key'));
    await waitFor(
      tester,
      find.text('Add a provider in Settings → Providers.'),
      timeout: const Duration(seconds: 5),
    );
    final a = (await journeyRows(RustGateway())).a;
    await openSettings(tester, 'Providers');
    final providers = find.byType(ProvidersPage);
    final row = find.descendant(of: providers, matching: find.text(a.name));
    await waitFor(tester, providers, timeout: const Duration(seconds: 5));
    await scrollTo(tester, row, providers);
    await tap(tester, row);
    final field = find.widgetWithText(TextField, 'API key');
    await waitFor(tester, field, timeout: const Duration(seconds: 5));
    setText(tester, field, 'test-key');
    await tap(tester, find.widgetWithText(FilledButton, 'Save key'));
    await waitFor(tester, find.text('Key saved.'));
    // Two Backs in a row: each waits for the transition to end (a Back during one finds two).
    await settledBack(tester); // the provider's page
    await settledBack(tester); // Providers
    // `Key saved.` still shows over the bottom of Settings, where Diagnostics ends up once
    // scrolled to: a tap there hits the snackbar (seen on the emulator, 2026-12-06).
    await waitUntil(
      tester,
      () => find.byType(SnackBar).evaluate().isEmpty,
      'the Key saved. snackbar gone',
      timeout: const Duration(seconds: 10),
    );
    // The list builds only the rows on screen (MCP servers pushed Diagnostics below them).
    await scrollTo(tester, find.text('Diagnostics'), find.byType(SettingsPage));
    await tap(tester, find.text('Diagnostics'));
    await waitFor(
      tester,
      find.text('running'),
      timeout: const Duration(seconds: 20),
    );
    await back(tester);
    // No default model yet (C5): the first send asks for one, never guesses.
    final model = (await RustGateway().models())
        .where((m) => m.provider == a.id)
        .firstOrNull;
    if (model == null) throw StateError('no model of ${a.id} is listed');
    final level = model.thinkingLevels.first;
    await goTo(tester, 'Chat');
    await waitUntil(tester, () => _conv != null, 'a conversation shown');
    final before = _answers().length;
    await send(tester, 'hello');
    await waitFor(
      tester,
      inSheet(
        find.text(
          'No default model yet. Choose a model for this conversation.',
        ),
      ),
    );
    // No default yet: the picker offers `Also make this the default`, on, so this one pick
    // also sets the default later conversations start from (C5).
    final makeDefault = inSheet(
      find.widgetWithText(SwitchListTile, 'Also make this the default'),
    );
    await waitFor(tester, makeDefault);
    if (!tester.widget<SwitchListTile>(makeDefault).value) {
      throw StateError('Also make this the default is off');
    }
    await pickModel(tester, model, level);
    await tap(tester, inSheet(find.widgetWithText(FilledButton, 'Continue')));
    // The mock's plain answer is `Hello there.` and what it checked (contains, not equals).
    await waitAnswer(tester, before, 'Hello there.');
    final stored = await RustGateway().defaultAgent();
    if (stored.provider != a.id || stored.modelId != model.id) {
      throw StateError(
        'the default is ${stored.provider}/${stored.modelId}, '
        'not ${a.id}/${model.id}',
      );
    }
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
        // The first conversation (root, 1, is hidden): a pin always names one.
        conversationId: '2',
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
    await goTo(tester, 'Inbox');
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
    // The row itself now reads Pinned to Home (disabled), not Pin to Home.
    expect(find.text('Pin to Home'), findsNothing);
    await goTo(tester, 'Home');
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
    await goTo(tester, 'Chat');
    await waitFor(
      tester,
      anyText('Action: sign_in'),
      timeout: const Duration(seconds: 10),
    );
  });

  pidroidTest('new_conversation_isolated', (tester) async {
    await startApp(tester);
    await openNewConversation(tester);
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
    await openDrawer(tester);
    final rows = find.descendant(
      of: find.byType(ShellDrawer),
      matching: find.byType(ListTile),
    );
    await waitFor(
      tester,
      find.descendant(of: rows, matching: anyText('pidroid-grep please')),
      timeout: const Duration(seconds: 5),
    );
    final count = rows.evaluate().length;
    if (count != 2) throw StateError('the list has $count rows, not 2');
    // The first conversation is titled by its first message: J1's `hello` (C5's first send).
    final first = listRow('hello', exact: true);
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

  pidroidTest('instructions_saved_and_reach_model', (tester) async {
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
    // The next request carries them (back to Settings, then to the shell).
    await back(tester);
    await back(tester);
    await openNewConversation(tester);
    final before = _answers().length;
    await send(tester, 'pidroid-probe:Be brief.');
    await waitAnswer(tester, before, 'Probe found');
  });

  journeys();
}

/// The newest `.md` file directly in [_testdocs] (J35), or `null`.
File? _newestMarkdown() {
  final dir = Directory(_testdocs);
  if (!dir.existsSync()) return null;
  final files =
      dir
          .listSync()
          .whereType<File>()
          .where((f) => f.path.endsWith('.md'))
          .toList()
        ..sort((a, b) => a.lastModifiedSync().compareTo(b.lastModifiedSync()));
  return files.isEmpty ? null : files.last;
}

/// The passphrase of `export_restore`'s backup (a test value).
const _backupPass = 'pw-journey';

/// The user journeys (docs/testing/user-journeys.md), after the plan 1c and 1d tests.
void journeys() {
  pidroidTest('approval_deny_inline', (tester) async {
    await startApp(tester);
    await openNewConversation(tester);
    const path = '/files/journey/denied.md';
    var before = await callTool(tester, 'write', {
      'path': path,
      'content': 'never',
    });
    await answerCard(tester, await cardWith(tester, path), 'Deny');
    await waitToolFailed(tester, before);
    // Nothing was written.
    before = await callTool(tester, 'read', {'path': path});
    await waitToolFailed(tester, before);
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
    await goTo(tester, 'Chat');
    before = await callTool(tester, 'write', {
      'path': path,
      'content': 'third',
    });
    await cardWith(tester, path);
    await waitFor(
      tester,
      drawerBadge('1'),
      timeout: const Duration(seconds: 5),
    );
    await goTo(tester, 'Inbox');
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
    await goTo(tester, 'Chat');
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

  pidroidTest('tool_row_and_thinking', (tester) async {
    // J27: an expanded tool row shows the whole call, one `key: value` line per argument, and
    // none of PiDroid's internals (`_pidroid`). Thinking rows are not walked here: the mock
    // sends no thinking blocks (desktop `thinking_shows_in_feed`,
    // core/pidroid-core/tests/ui_conversation.rs).
    await startApp(tester);
    await openNewConversation(tester);
    const path = '/resources/skills/a2ui/SKILL.md';
    final before = await callTool(tester, 'read', {'path': path});
    await answerWithoutCard(tester, before, 'Tool result:');
    final row = find
        .ancestor(of: anyText('SKILL.md'), matching: find.byType(ToolRow))
        .first;
    await waitFor(tester, row, timeout: const Duration(seconds: 5));
    await tap(
      tester,
      find.descendant(of: row, matching: find.byTooltip('Show output')),
    );
    await waitFor(
      tester,
      find.descendant(of: row, matching: anyText('path: $path')),
      timeout: const Duration(seconds: 5),
    );
    if (find
        .descendant(of: row, matching: anyText('_pidroid'))
        .evaluate()
        .isNotEmpty) {
      throw StateError('the expanded row shows "_pidroid"');
    }
  });

  pidroidTest('skill_invoke_from_composer', (tester) async {
    // J28 (plan 2d Task 4, owner answer 6): a reviewed skill chosen in the composer's `/` sheet
    // (Prompts and skills; plan 2f Task 3) reaches the model as upstream's skill block before the typed text; the
    // transcript shows a `Skill: <name>` chip and the typed text, never the body. The skill is
    // seeded through the debug channel (written to /files/skills and approved as the review
    // screen will), and the mock's `pidroid-probe-user:` looks for the body's marker in the
    // user message outside the typed text.
    await startApp(tester);
    await openNewConversation(tester);
    const name = 'j28-notes';
    final out = await _debug.invokeMethod<String>('debugCall', {
      'op': 'seedSkill',
      'args': jsonEncode({
        'dir': name,
        'name': name,
        'skillMd':
            '---\nname: $name\ndescription: Journey 28 notes.\n---\n'
            'Keep the notes short. J28-BODY-MARKER\n',
      }),
    });
    if (out == null || out.contains('"error"')) {
      throw StateError('seedSkill: $out');
    }
    await tap(tester, find.byTooltip('Prompts and skills'));
    await waitFor(tester, inSheet(find.text('Skills')));
    await tap(tester, inSheet(find.text(name)));
    await waitFor(
      tester,
      find.widgetWithText(InputChip, 'Skill: $name'),
      timeout: const Duration(seconds: 5),
    );
    const typed = 'pidroid-probe-user:J28-BODY-MARKER';
    final before = _answers().length;
    await send(tester, typed);
    await waitAnswer(tester, before, 'Probe found');
    // The chip and the typed text show in the transcript; the body does not.
    await waitFor(
      tester,
      find.widgetWithText(Chip, 'Skill: $name'),
      timeout: const Duration(seconds: 5),
    );
    await waitFor(tester, anyText(typed), timeout: const Duration(seconds: 5));
    final user = _conv!.items.lastWhere((i) => i.kind == UiItemKind.user);
    if (user.skill != name || user.text != typed) {
      throw StateError('the user row is ${user.skill}: ${user.text}');
    }
    if (anyText('Keep the notes short').evaluate().isNotEmpty) {
      throw StateError("the transcript shows the skill's body");
    }
    if (find.widgetWithText(InputChip, 'Skill: $name').evaluate().isNotEmpty) {
      throw StateError('the composer still holds the skill');
    }
    await goTo(tester, 'Inbox');
    await waitFor(tester, find.text('Nothing needs you.'));
  });

  pidroidTest('skill_import_review', (tester) async {
    // J29 (plan 2d Task 5, owner answers 1 and 2): a skill archive imported in Settings →
    // Skills is reviewed (Rust's name and SKILL.md) and turned on, and the next request lists
    // it. An edit through the agent's own tools (one character appended, the frontmatter
    // kept: preflight F11) unlists it and shows `Changed since review` until it is reviewed
    // and turned on again. Each probe runs in a new conversation: a conversation's later
    // requests still carry the section its first one sent.
    const name = 'j29-checklist';
    const skillMd =
        '---\nname: $name\ndescription: Journey 29 checklist.\n---\nCheck every item.\n';
    // In the shared Downloads: the document picker refuses PiDroid's own providers (F2).
    await _debug.invokeMethod<String>('download', {
      'name': 'j29-skill.zip',
      'base64': base64Encode(
        storedZip({'$name/SKILL.md': utf8.encode(skillMd)}),
      ),
    });
    await startApp(tester);
    final row = find.byKey(const ValueKey('skill:user/$name'));
    Finder chip(String text) =>
        find.descendant(of: row, matching: find.widgetWithText(Chip, text));

    // Turn on pops the review; the Skills page under it already shows the chip, so the route
    // must be gone before Back leaves Skills for Settings (which has the drawer).
    Future<void> reviewClosedOn() async {
      await waitFor(tester, chip('On'), timeout: const Duration(seconds: 30));
      await waitUntil(
        tester,
        () => find.byType(SkillReviewPage).evaluate().isEmpty,
        'the review closed',
      );
      await tester.pump(
        const Duration(milliseconds: 400),
      ); // the route transition
      await back(tester);
    }

    Future<void> probe(String want) async {
      await openNewConversation(tester);
      final before = _answers().length;
      // The opening tag and the name are enough: the probe searches the request as JSON text
      // (the mock's `before_last`).
      await send(tester, 'pidroid-probe:<name>$name');
      try {
        await waitAnswer(tester, before, want);
      } on TimeoutException catch (e) {
        throw TimeoutException('${e.message} (showing: ${shownTexts()})');
      }
    }

    await openSettings(tester, 'Skills');
    await waitFor(tester, find.byType(SkillsPage));
    final away = _lifecycle.away;
    drive(
      'sleep 2 ; tap Show roots ; tap Downloads ; sleep 2 ; pick j29-skill.zip',
    );
    await tapAway(tester, find.widgetWithText(TextButton, 'Import'));
    await awayAndBack(tester, away);
    await waitFor(
      tester,
      find.byType(SkillReviewPage),
      timeout: const Duration(seconds: 30),
    );
    await waitFor(tester, find.text(name), timeout: const Duration(seconds: 5));
    await waitFor(
      tester,
      find.text(skillMd),
      timeout: const Duration(seconds: 5),
    );
    await tap(tester, find.widgetWithText(FilledButton, 'Turn on'));
    await reviewClosedOn();
    await probe('Probe found');

    // One character appended to SKILL.md with `edit` (the write card, Allow once).
    await openNewConversation(tester);
    const path = '/files/skills/$name/SKILL.md';
    final before = await callTool(tester, 'edit', {
      'path': path,
      'edits': [
        {'oldText': 'Check every item.', 'newText': 'Check every item.!'},
      ],
    });
    await answerCard(
      tester,
      await cardWith(tester, path),
      'Allow',
      scope: 'Once',
    );
    await waitAnswer(tester, before, 'Tool result:');
    await probe('Probe missing');

    await openSettings(tester, 'Skills');
    await waitFor(
      tester,
      chip('Changed since review'),
      timeout: const Duration(seconds: 30),
    );
    await tap(
      tester,
      find.descendant(
        of: row,
        matching: find.widgetWithText(TextButton, 'Review'),
      ),
    );
    await waitFor(tester, find.byType(SkillReviewPage));
    await waitFor(
      tester,
      anyText('Check every item.!'),
      timeout: const Duration(seconds: 5),
    );
    await tap(tester, find.widgetWithText(FilledButton, 'Turn on'));
    await reviewClosedOn();
    await probe('Probe found');
  });

  pidroidTest('skill_propose_add', (tester) async {
    // J30 (plan 2d Task 6, owner answer 3): the agent drafts a skill in
    // /workspace/skill-drafts (no card: the workspace) and proposes it; the Inbox card shows
    // its SKILL.md, and Add writes exactly that snapshot to /files/skills, reviewed and on, so
    // the next request lists it and Settings → Skills shows On.
    const name = 'j30-trip';
    const skillMd =
        '---\nname: $name\ndescription: Journey 30 trip planner.\n---\nPack light.\n';
    await startApp(tester);
    await openNewConversation(tester);
    var before = await callTool(tester, 'write', {
      'path': '/workspace/skill-drafts/$name/SKILL.md',
      'content': skillMd,
    });
    await answerWithoutCard(tester, before, 'Tool result:');
    before = await callTool(tester, 'propose_skill', {'name': name});
    try {
      await answerWithoutCard(tester, before, 'Proposed skill $name;');
    } on TimeoutException catch (e) {
      final last = _answers().length > before ? _answers().last : '(none)';
      throw TimeoutException('${e.message} (last answer: $last)');
    }
    await goTo(tester, 'Inbox');
    final card = find.ancestor(
      of: find.text('Add skill $name?'),
      matching: find.byType(SkillCard),
    );
    await waitFor(tester, card, timeout: const Duration(seconds: 10));
    await waitFor(
      tester,
      find.descendant(of: card, matching: find.text(skillMd)),
      timeout: const Duration(seconds: 5),
    );
    await tap(
      tester,
      find.descendant(
        of: card,
        matching: find.widgetWithText(FilledButton, 'Add'),
      ),
    );
    await waitUntil(
      tester,
      () => card.evaluate().isEmpty,
      'the skill card answered',
      timeout: const Duration(seconds: 30),
    );
    // A new conversation: a conversation's later requests carry the section its first sent.
    // The opening tag and the name are enough: the probe reads the request as JSON (see J29).
    await openNewConversation(tester);
    before = _answers().length;
    await send(tester, 'pidroid-probe:<name>$name');
    await waitAnswer(tester, before, 'Probe found');
    await openSettings(tester, 'Skills');
    await waitFor(
      tester,
      find.descendant(
        of: find.byKey(const ValueKey('skill:user/$name')),
        matching: find.widgetWithText(Chip, 'On'),
      ),
      timeout: const Duration(seconds: 30),
    );
  });

  pidroidTest('extension_skill_install', (tester) async {
    // J31 (plan 2d Task 7, owner answers 10–12): an extension brings a skill. The agent copies
    // the shipped `skill-pack` example (text only) into its drafts and proposes it; the Inbox
    // card lists the skill, and Install adds it reviewed and on, so the next request lists it
    // at the active version's real path. The agent reads the installed files with no card,
    // and a write there is denied, also with no card. Settings → Skills shows the skill's
    // source and no Delete.
    const dir = '/extensions/skill-pack/1.0.0/skills/trip-notes';
    await startApp(tester);
    await openNewConversation(tester);
    var before = await callTool(tester, 'codemode', {
      'code':
          'const from = "/resources/examples/extensions/skill-pack/"; '
          'const to = "/workspace/ext-drafts/skill-pack/"; '
          'for (const f of ["package.json", "index.ts", "test.ts", "skills/trip-notes/SKILL.md"]) '
          'await tools.write({ path: to + f, content: await tools.read({ path: from + f }) }); '
          'return "copied";',
    });
    await answerWithoutCard(tester, before, 'copied');
    before = await callTool(tester, 'propose_extension', {
      'name': 'skill-pack',
    });
    await answerWithoutCard(tester, before, 'Proposed skill-pack 1.0.0');
    await goTo(tester, 'Inbox');
    final install = find.ancestor(
      of: find.text('Install skill-pack 1.0.0?'),
      matching: find.byType(ExtensionCard),
    );
    await waitFor(tester, install, timeout: const Duration(seconds: 30));
    for (final text in [
      'trip-notes: Keep notes for a trip',
      'Installing adds these skills. Their files are shown above.',
    ]) {
      await waitFor(
        tester,
        find.descendant(of: install, matching: anyText(text)),
        timeout: const Duration(seconds: 5),
      );
    }
    await tap(
      tester,
      find.descendant(
        of: install,
        matching: find.widgetWithText(FilledButton, 'Install'),
      ),
    );
    await waitUntil(
      tester,
      () => install.evaluate().isEmpty,
      'the install card answered',
      timeout: const Duration(seconds: 30),
    );

    // A new conversation: a conversation's later requests carry the section its first sent.
    // The needle holds a path: the mock searches the request as JSON text, `/` written as is.
    await openNewConversation(tester);
    before = _answers().length;
    await send(tester, 'pidroid-probe:<location>$dir/SKILL.md');
    try {
      await waitAnswer(tester, before, 'Probe found');
    } on TimeoutException catch (e) {
      final last = _answers().length > before ? _answers().last : '(none)';
      throw TimeoutException('${e.message} (last answer: $last)');
    }
    before = await callTool(tester, 'read', {'path': '$dir/SKILL.md'});
    await answerWithoutCard(tester, before, 'Keep notes for a trip');
    before = await callTool(tester, 'write', {
      'path': '/extensions/skill-pack/1.0.0/x.md',
      'content': 'x',
    });
    await answerWithoutCard(tester, before, 'CapabilityDenied');

    await openSettings(tester, 'Skills');
    // Below the fold since the Import caption row (plan 2f Task 8).
    final row = await skillRowWithChip(
      tester,
      'ext/skill-pack/skills/trip-notes',
      'On',
    );
    for (final text in ['trip-notes', 'From extension skill-pack 1.0.0']) {
      if (find
          .descendant(of: row, matching: find.text(text))
          .evaluate()
          .isEmpty) {
        throw StateError('no "$text" in the row (showing: ${shownTexts()})');
      }
    }
    if (find
        .descendant(
          of: row,
          matching: find.widgetWithText(TextButton, 'Delete'),
        )
        .evaluate()
        .isNotEmpty) {
      throw StateError('an extension skill offers Delete');
    }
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
    // Once: no grant is left for page.test (J23 starts without one).
    await answerCard(tester, card, 'Allow page', scope: 'Once');
    final answer = await waitAnswer(tester, before, 'heron waits by the river');
    for (final want in ['HTTP 200', 'Field notes', 'second item']) {
      if (!answer.contains(want)) throw StateError('no "$want" in: $answer');
    }
    for (final hidden in ['script-text-must-not-show', 'color: red']) {
      if (answer.contains(hidden)) throw StateError('"$hidden" in: $answer');
    }
  });

  pidroidTest('request_grant_then_fetch', (tester) async {
    // J23: the agent asks for a page up front (request_grant); the card's "Allow page" for
    // 1 hour (request_grant's card takes no Once) grants it, and the fetch then runs without
    // asking. No grant for page.test is left before it: web_fetch_html's "Allow page" was Once.
    await startApp(tester);
    await openNewConversation(tester);
    const url = 'http://page.test/page/article.html';
    var before = await callTool(tester, 'request_grant', {
      'capability': {'kind': 'net', 'origin': 'http://page.test', 'url': url},
      'reason': 'read the notes',
    });
    await answerCard(
      tester,
      await cardWith(tester, 'http://page.test'),
      'Allow page',
      scope: '1 hour',
    );
    await waitAnswer(
      tester,
      before,
      'Tool result: The user answered. Retry the original call. If they allowed '
      'only that page, other URLs still need approval.',
    );
    // The row names the tool, not its raw arguments.
    final row = find.ancestor(
      of: anyText('Permission request'),
      matching: find.byType(ToolRow),
    );
    await waitFor(tester, row, timeout: const Duration(seconds: 5));
    if (find
        .descendant(of: row, matching: anyText('{"kind"'))
        .evaluate()
        .isNotEmpty) {
      throw StateError('the request_grant row shows its raw JSON');
    }
    before = await callTool(tester, 'web_fetch', {'url': url});
    await answerWithoutCard(tester, before, 'heron');
  });

  pidroidTest('web_site_grant_and_redirect', (tester) async {
    // J8b (then J8c, below): a page that redirects within its site. web_fetch asks for each redirect hop that
    // needs approval on its own card in the chat (the call parks again): "Allow page" (Once)
    // covers only that page, so the hop to its target raises a second card; "Allow site"
    // (1 hour) covers the target too, so the redirect is followed with no second card. A
    // redirect from page.test to a device on the local network (127.0.0.1) then asks on a
    // local-network card: Allow once or Deny only, even with the site grant.
    // request_grant_then_fetch's 1-hour page grant on the target goes first.
    const moved = 'http://page.test/page/moved.html';
    await startApp(tester);
    await revokePageTestGrants(tester);
    await openNewConversation(tester);

    // The page only: the redirect hop asks on a second card.
    var before = await callTool(tester, 'web_fetch', {'url': moved});
    var card = await cardWith(tester, 'moved.html');
    await waitFor(
      tester,
      find.descendant(
        of: card,
        matching: anyText(
          'Site options allow any request, not just this page.',
        ),
      ),
    );
    // `.test` is no registrable domain: no subdomain option.
    if (find
        .descendant(of: card, matching: anyText('Allow site and subdomains'))
        .evaluate()
        .isNotEmpty) {
      throw StateError('the page.test card offers "Allow site and subdomains"');
    }
    await answerCard(tester, card, 'Allow page', scope: 'Once');
    final hop = await cardWith(tester, 'article.html');
    if (find
        .ancestor(
          of: anyText('moved.html'),
          matching: find.byType(ApprovalCard),
        )
        .evaluate()
        .isNotEmpty) {
      throw StateError('the first card is still shown with the hop\'s card');
    }
    await answerCard(tester, hop, 'Allow page', scope: 'Once');
    await waitAnswer(tester, before, 'heron');
    // Asked in the chat: nothing for the Inbox.
    await goTo(tester, 'Inbox');
    await waitFor(tester, find.text('Nothing needs you.'));

    // The site (both page answers were Once, so no grant is left; revoked anyway): the same
    // fetch follows the redirect with no second card.
    await revokePageTestGrants(tester);
    await goTo(tester, 'Chat');
    before = await callTool(tester, 'web_fetch', {'url': moved});
    card = await cardWith(tester, 'moved.html');
    await answerCard(tester, card, 'Allow site', scope: '1 hour');
    await waitUntil(
      tester,
      () => find.byType(ApprovalCard).evaluate().isEmpty,
      'the site card answered',
    );
    await answerWithoutCard(tester, before, 'heron');

    // A redirect to the local network: page.test (allowed for the site) sends the fetch to
    // http://127.0.0.1:18080 (the mock), another origin at a private address.
    before = await callTool(tester, 'web_fetch', {
      'url': 'http://page.test/page/lan.html',
    });
    card = await cardWith(
      tester,
      'web_fetch wants to open a page on a device on your local network: 127.0.0.1',
    );
    for (final absent in ['Allow site', 'Allow page', '1 hour']) {
      if (find
          .descendant(of: card, matching: anyText(absent))
          .evaluate()
          .isNotEmpty) {
        throw StateError('the local-network card offers "$absent"');
      }
    }
    await answerCard(tester, card, 'Allow once');
    await waitAnswer(tester, before, 'heron');

    // J8c: a "site and subdomains" grant. http://example.com/page/sub.html redirects to
    // http://www.example.com/page/article.html (the debug core sends both origins to the mock;
    // `.test` is not in the Public Suffix List, `example.com` is a registrable domain). The card
    // reads `web_fetch wants to open a page on example.com`, shows the URL once and offers
    // "Allow site and subdomains"; with it (1 hour, picked) the hop to www.example.com is
    // covered, so no second card shows.
    const subUrl = 'http://example.com/page/sub.html';
    before = await callTool(tester, 'web_fetch', {'url': subUrl});
    card = await cardWith(
      tester,
      'web_fetch wants to open a page on example.com',
    );
    final urls = find
        .descendant(of: card, matching: anyText(subUrl))
        .evaluate();
    if (urls.length != 1) {
      throw StateError('the card shows the URL ${urls.length} times');
    }
    await answerCard(
      tester,
      card,
      'Allow site and subdomains',
      scope: '1 hour',
    );
    await waitUntil(
      tester,
      () => find.byType(ApprovalCard).evaluate().isEmpty,
      'the subdomain card answered',
    );
    await answerWithoutCard(tester, before, 'heron');

    // Later tests start clean.
    await revokePageTestGrants(tester);
  });

  pidroidTest('codemode_card_in_chat', (tester) async {
    // J24: a codemode script's nested call asks on the card in the chat, under the script's own
    // row ("Run script"); Allow (Once) lets the script go on, and it completes.
    await startApp(tester);
    await openNewConversation(tester);
    const path = '/files/codemode-j24.md';
    final before = await callTool(tester, 'codemode', {
      'code':
          'await tools.write({ path: "$path", content: "from a script" }); '
          'return "written";',
    });
    final card = await cardWith(tester, path);
    // The card's row is the script's: the nearest keyed row around the card holds "Run script".
    final row = find
        .ancestor(
          of: card,
          matching: find.byWidgetPredicate(
            (w) =>
                w is Column &&
                w.key is ValueKey<String> &&
                !(w.key! as ValueKey<String>).value.startsWith('approval:'),
          ),
        )
        .first;
    if (find
        .descendant(of: row, matching: find.text('Run script'))
        .evaluate()
        .isEmpty) {
      throw StateError('the card is not under the script\'s row');
    }
    await answerCard(tester, card, 'Allow', scope: 'Once');
    await waitAnswer(tester, before, 'Script completed');
    await waitAnswer(tester, before, 'written');
    // Asked in the chat: nothing for the Inbox.
    await goTo(tester, 'Inbox');
    await waitFor(tester, find.text('Nothing needs you.'));
  });

  pidroidTest('extension_fetch_card', (tester) async {
    // J26: an installed extension's plain fetch asks on the card. The agent copies the shipped
    // example `fetch-page` (plain `fetch` with the call's signal, no approval code, no declared
    // capability) into its drafts with a script, proposes it, and the user installs it from the
    // Inbox. Its first request then asks on the call's card ("Allow page", Once, covers that
    // page only), and the redirect it follows asks on a second card, as web_fetch's do (J8b).
    const moved = 'http://page.test/page/moved.html';
    await startApp(tester);
    await revokePageTestGrants(tester);
    await openNewConversation(tester);
    var before = await callTool(tester, 'codemode', {
      'code':
          'const from = "/resources/examples/extensions/fetch-page/"; '
          'const to = "/workspace/ext-drafts/fetch-page/"; '
          'for (const f of ["package.json", "index.ts", "test.ts"]) '
          'await tools.write({ path: to + f, content: await tools.read({ path: from + f }) }); '
          'return "copied";',
    });
    await answerWithoutCard(tester, before, 'copied');
    before = await callTool(tester, 'propose_extension', {
      'name': 'fetch-page',
    });
    await answerWithoutCard(tester, before, 'Proposed fetch-page 1.0.0');
    await goTo(tester, 'Inbox');
    final install = find.ancestor(
      of: find.text('Install fetch-page 1.0.0?'),
      matching: find.byType(ExtensionCard),
    );
    await waitFor(tester, install);
    await waitFor(
      tester,
      find.descendant(of: install, matching: anyText('Tests: passed: 1 test')),
      timeout: const Duration(seconds: 5),
    );
    await tap(
      tester,
      find.descendant(
        of: install,
        matching: find.widgetWithText(FilledButton, 'Install'),
      ),
    );
    await waitUntil(
      tester,
      () => install.evaluate().isEmpty,
      'the install card answered',
      timeout: const Duration(seconds: 30),
    );
    await goTo(tester, 'Chat');

    before = await callTool(tester, 'fetch_page', {'url': moved});
    final card = await cardWith(tester, 'moved.html');
    await answerCard(tester, card, 'Allow page', scope: 'Once');
    final hop = await cardWith(tester, 'article.html');
    await answerCard(tester, hop, 'Allow page', scope: 'Once');
    final answer = await waitAnswer(tester, before, 'heron waits by the river');
    if (!answer.contains('HTTP 200')) {
      throw StateError('no "HTTP 200" in: $answer');
    }
    // Asked in the chat: nothing for the Inbox.
    await goTo(tester, 'Inbox');
    await waitFor(tester, find.text('Nothing needs you.'));
    await revokePageTestGrants(tester);
  });

  pidroidTest('surface_checkbox_toggles', (tester) async {
    // J10b: a bound CheckBox in an inline surface toggles, and keeps its state while the
    // conversation goes on; a long message scrolls the feed (no inner scroll box).
    await startApp(tester);
    await openNewConversation(tester);
    _checkboxConversation = _conv!.conversationId;
    var before = await callTool(tester, 'render_ui', {
      'ui':
          '<a2ui>\nsurface("list")\nroot = Column([CheckBox("Milk", \$/milk)])\n'
          '\$/milk = false\n</a2ui>',
    });
    await waitAnswer(tester, before, 'Tool result:');
    final box = find.byType(Checkbox);
    bool? checked() => tester.widget<Checkbox>(box.first).value;
    await waitFor(tester, box);
    if (checked() != false) throw StateError('the box starts ${checked()}');
    await tap(tester, find.text('Milk'));
    await waitUntil(tester, () => checked() == true, 'the box checked');
    before = _answers().length;
    await send(tester, 'hello');
    await waitAnswer(tester, before, 'Hello there.');
    await waitFor(tester, box);
    if (checked() != true) {
      throw StateError('the box reads ${checked()} after a turn');
    }

    before = _answers().length;
    await send(
      tester,
      ['A long list:', for (var i = 1; i <= 200; i++) 'line $i'].join('\n'),
    );
    await waitAnswer(tester, before, 'Hello there.');
    // The feed (reverse: its end at offset 0) moves when dragged on the long message, which
    // fills the view above the answer.
    final feed = find
        .descendant(
          of: find.byType(ConversationPage),
          matching: find.byType(Scrollable),
        )
        .first;
    await waitFor(tester, anyText('line 200'));
    await tester.dragFrom(tester.getCenter(feed), const Offset(0, 300));
    await tester.pump(const Duration(milliseconds: 500));
    final pixels = tester.state<ScrollableState>(feed).position.pixels;
    if (pixels < 100) {
      throw StateError('the feed moved $pixels px on a 300 px drag');
    }
  });

  pidroidTest('surface_updates_in_place', (tester) async {
    // J10c: render_ui updates a surface in place, in the chat and on its pinned Home copy. The
    // tracker's `Add task` event carries `userMessage` = a `pidroid-call:render_ui` marker
    // (the mock reads it from the action turn's `<ui_action>` frame), so the action's answer is
    // the update `$/tasks/1 = {"title": "Second"}`. Tapped on Home: Home shows `Second`; the
    // chat keeps one tracker surface, now showing `Second`, and an `Updated "tracker" above`
    // row, and no `Replaced below`.
    await startApp(tester);
    await openNewConversation(tester);
    const update =
        '<a2ui>\nsurface("tracker", update=true)\n\$/tasks/1 = {"title": "Second"}\n</a2ui>';
    final userMessage = 'pidroid-call:render_ui ${jsonEncode({'ui': update})}';
    final ui =
        '<a2ui>\nsurface("tracker")\nroot = Column([title, list, add])\n'
        'title = Text("Tasks")\nlist = List(_template(\$/tasks, row))\n'
        'row = Text(\$title)\n'
        'add = Button(addLabel, "primary", '
        'Event("add_task", userMessage=${expressString(userMessage)}))\n'
        'addLabel = Text("Add task")\n\$/tasks = [{"title": "First"}]\n</a2ui>';
    var before = await callTool(tester, 'render_ui', {'ui': ui});
    await waitAnswer(tester, before, 'Tool result: Shown: tracker.');
    final chat = find.byType(ConversationPage);
    await waitFor(
      tester,
      find.descendant(of: chat, matching: anyText('First')),
    );
    await tap(
      tester,
      find.descendant(of: chat, matching: find.text('Pin to Home')),
    );
    await waitFor(
      tester,
      find.text('Pinned to Home'),
      timeout: const Duration(seconds: 5),
    );
    // The row itself now reads Pinned to Home (disabled), not Pin to Home.
    expect(find.text('Pin to Home'), findsNothing);

    await goTo(tester, 'Home');
    final home = find.byType(HomePage);
    before = _answers().length;
    await tap(tester, find.descendant(of: home, matching: anyText('Add task')));
    // On Home: the answer from the core (the chat is not on screen).
    const updated =
        'Tool result: Updated in place: tracker. Pinned copies on Home updated: 1.';
    await waitUntil(
      tester,
      () => _answers().length > before && _answers().last.contains(updated),
      'the update answered (answers now: ${_answers().skip(before).toList()})',
      timeout: const Duration(seconds: 30),
    );
    await waitFor(
      tester,
      find.descendant(of: home, matching: anyText('Second')),
      timeout: const Duration(seconds: 10),
    );

    await goTo(tester, 'Chat');
    final surfaces = find.descendant(
      of: chat,
      matching: find.byType(InlineSurface),
    );
    await waitFor(
      tester,
      find.descendant(of: surfaces, matching: anyText('Second')),
    );
    final n = surfaces.evaluate().length;
    if (n != 1) throw StateError('the chat shows $n surfaces, not 1');
    await waitFor(
      tester,
      find.descendant(of: chat, matching: find.text('Updated "tracker" above')),
      timeout: const Duration(seconds: 5),
    );
    if (find
        .descendant(of: chat, matching: find.text('Replaced below'))
        .evaluate()
        .isNotEmpty) {
      throw StateError('the chat shows "Replaced below"');
    }
  });

  pidroidTest('drawer_navigation', (tester) async {
    // J21: every destination from the drawer, with its title in the app bar; the drawer lists
    // the conversations, and a row opens its own entries.
    await startApp(tester);
    for (final d in ['Home', 'Inbox', 'Settings']) {
      await goTo(tester, d);
      await waitFor(
        tester,
        appBarTitle(d),
        timeout: const Duration(seconds: 5),
      );
    }
    await goTo(tester, 'Chat');
    final metas = await RustGateway().conversations().first;
    final shown = metas.where((m) => m.id == _conv?.conversationId).first;
    await waitFor(
      tester,
      appBarTitle(shown.title.isEmpty ? 'Untitled' : shown.title),
      timeout: const Duration(seconds: 5),
    );
    await openDrawer(tester);
    for (final m in metas) {
      if (m.title.isEmpty) continue;
      await drawerRow(tester, m.title);
    }
    final target = metas.where((m) => m.id == _checkboxConversation).first;
    // Back to the top: [drawerRow] scrolls down only, and the rows above were passed.
    await tester.drag(
      inDrawer(find.byType(Scrollable)).first,
      const Offset(0, 5000),
    );
    await tester.pump(const Duration(milliseconds: 500));
    await tap(tester, await drawerRow(tester, target.title));
    await drawerClosed(tester);
    await waitUntil(
      tester,
      () => _conv?.conversationId == target.id,
      'the row\'s conversation shown',
    );
    // Its own entries: the long message at the end, the surface further up.
    await waitFor(
      tester,
      anyText('line 200'),
      timeout: const Duration(seconds: 5),
    );
    await tester.scrollUntilVisible(
      find.text('Milk'),
      500,
      scrollable: find
          .descendant(
            of: find.byType(ConversationPage),
            matching: find.byType(Scrollable),
          )
          .first,
    );
  });

  pidroidTest('model_picker_reaches_model', (tester) async {
    // J22: the chat's stats line opens the model picker; the pick (an **A** model other than the
    // default J1 set) reaches the model's requests, and the line shows A's badge and, after an
    // answer, the model's context window.
    final a = (await journeyRows(RustGateway())).a;
    final model = (await aModels())[1];
    final level = model.thinkingLevels.last;
    await startApp(tester);
    await openNewConversation(tester);
    await openModelPicker(tester);
    // Grouped by provider: A's header (Rust text) heads its rows.
    await waitFor(tester, inSheet(find.text(a.name)));
    await pickModel(tester, model, level);
    await closeSheet(tester);
    await waitFor(
      tester,
      anyText('${model.name} · thinking $level'),
      timeout: const Duration(seconds: 10),
    );
    await waitFor(tester, statsBadge(a.name));
    final before = _answers().length;
    await send(tester, 'pidroid-probe:${model.id}');
    await waitAnswer(tester, before, 'Probe found');
    final window = formatTokens(model.contextWindow.toInt());
    await waitFor(
      tester,
      find.descendant(
        of: find.byType(ChatStatsLine),
        matching: find.byWidgetPredicate(
          (w) => w is Text && (w.data?.endsWith('/ $window') ?? false),
        ),
      ),
      timeout: const Duration(seconds: 10),
    );
  });

  pidroidTest('model_unavailable_requires_pick', (tester) async {
    // J22: a conversation whose model pi-ai no longer lists (set to an unknown id by a debug
    // hook): Send opens the required picker with Rust's reason (never a silent fallback);
    // after a pick of an **A** model, the message is sent.
    final model = (await aModels())[1];
    final level = model.thinkingLevels.last;
    await startApp(tester);
    await openNewConversation(tester);
    final id = _conv!.conversationId;
    final out = await _debug.invokeMethod<String>('debugCall', {
      'op': 'configureModelUnchecked',
      'args': jsonEncode({'conversationId': id, 'modelId': 'model-gone'}),
    });
    if (out == null || out.contains('"error"')) {
      throw StateError('configureModelUnchecked: $out');
    }
    final before = _answers().length;
    await send(tester, 'hello after the model went');
    await waitFor(
      tester,
      inSheet(
        anyText(
          "This conversation's model is no longer available; choose another",
        ),
      ),
    );
    await pickModel(tester, model, level);
    await tap(tester, inSheet(find.widgetWithText(FilledButton, 'Continue')));
    await waitAnswer(tester, before, 'Hello there.');
    await waitFor(
      tester,
      anyText('${model.name} · thinking $level'),
      timeout: const Duration(seconds: 10),
    );
  });

  pidroidTest('settings_default_model', (tester) async {
    // J22: Settings → Default model reads `<A> · <the default J1 set>` (the chat pickers above
    // changed only their conversations); another **A** model picked here is what a new
    // conversation starts from.
    final a = (await journeyRows(RustGateway())).a;
    final models = await aModels();
    final stored = await RustGateway().defaultAgent();
    final current = models
        .where((m) => m.id == stored.modelId && m.provider == stored.provider)
        .firstOrNull;
    if (current == null) {
      throw StateError(
        'the default ${stored.provider}/${stored.modelId} is not an A model',
      );
    }
    final next = models.firstWhere((m) => m.id != current.id);
    final level = next.thinkingLevels.last;
    await startApp(tester);
    await goTo(tester, 'Settings');
    final tile = find.ancestor(
      of: find.text('Default model'),
      matching: find.byType(ListTile),
    );
    final levelTile = find.ancestor(
      of: find.text('Default thinking level'),
      matching: find.byType(ListTile),
    );
    await waitFor(
      tester,
      find.descendant(of: tile, matching: find.text(current.name)),
    );
    await waitFor(
      tester,
      find.descendant(of: tile, matching: find.text(a.name)),
    );
    await tap(tester, tile);
    await pickModel(tester, next, level);
    await closeSheet(tester);
    await waitFor(
      tester,
      find.descendant(of: tile, matching: find.text(next.name)),
    );
    await waitFor(
      tester,
      find.descendant(of: levelTile, matching: find.text(level)),
    );
    await openNewConversation(tester);
    final before = _answers().length;
    await send(tester, 'pidroid-probe:${next.id}');
    await waitAnswer(tester, before, 'Probe found');
    await waitFor(
      tester,
      anyText('${next.name} · thinking $level'),
      timeout: const Duration(seconds: 10),
    );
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
    // Rename, pin and search in the drawer (typed on the device keyboard), open one, system
    // Back (the drawer closes first, then Chat goes Home), and switch to another.
    await startApp(tester);
    await openDrawer(tester);
    final grep = await drawerRow(tester, 'pidroid-grep please');
    await waitFor(tester, grep, timeout: const Duration(seconds: 5));
    await longPressFor(tester, grep, find.text('Pin'));
    await tap(tester, find.text('Pin'));
    // The sheet's exit transition first; then the pinned row is first: back to the top.
    await waitUntil(
      tester,
      () => find.byType(BottomSheet).evaluate().isEmpty,
      'the sheet closed',
    );
    await tester.pump(const Duration(milliseconds: 500));
    await tester.drag(
      inDrawer(find.byType(Scrollable)).first,
      const Offset(0, 5000),
    );
    await tester.pump(const Duration(milliseconds: 500));
    await waitFor(
      tester,
      find.descendant(of: grep, matching: find.byIcon(Icons.push_pin)),
      timeout: const Duration(seconds: 5),
    );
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
      of: find.byType(ShellDrawer),
      matching: find.byType(ListTile),
    );
    if (find
        .descendant(of: rows.first, matching: anyText('Garden plans'))
        .evaluate()
        .isEmpty) {
      throw StateError('the pinned conversation is not first');
    }
    final count = rows.evaluate().length;
    // Open it from the same list (J14; see live_binding.dart): its new title in the app bar,
    // its own entries.
    await tap(tester, garden);
    await drawerClosed(tester);
    await waitFor(tester, appBarTitle('Garden plans'));
    await waitFor(
      tester,
      anyText('needle in /files'),
      timeout: const Duration(seconds: 5),
    );
    // System Back (PopScope): an open drawer closes first, then Chat goes Home; neither
    // leaves the app.
    final awayBack = _lifecycle.away;
    await openDrawer(tester);
    drive('back');
    await waitUntil(
      tester,
      () => find.byType(ShellDrawer).evaluate().isEmpty,
      'Back closing the drawer',
      timeout: const Duration(seconds: 60),
    );
    await waitFor(tester, appBarTitle('Garden plans'));
    drive('back');
    await waitFor(
      tester,
      appBarTitle('Home'),
      timeout: const Duration(seconds: 60),
    );
    if (awayBack != _lifecycle.away) {
      throw StateError('Back left the app');
    }
    // Search: typed by the device keyboard (the field's own input path).
    await openDrawer(tester);
    await tap(tester, inDrawer(find.byType(SearchBar)));
    final away = _lifecycle.away;
    drive('sleep 2 ; type rden');
    await waitUntil(
      tester,
      () =>
          rows.evaluate().length == 1 &&
          find
              .descendant(of: rows, matching: anyText('Garden plans'))
              .evaluate()
              .isNotEmpty,
      'the search leaving the one matching row (of $count)',
      timeout: const Duration(seconds: 60),
    );
    if (away != _lifecycle.away) {
      throw StateError('the app left the foreground');
    }
    // Switch: the first conversation shows its own entries. A new app (the shell's state goes:
    // `startApp` alone would keep it, the list and its search on screen, as pumping the same
    // widget types again updates them in place).
    await tester.pumpWidget(const SizedBox.shrink());
    await startApp(tester);
    await openDrawer(tester);
    // Titled by its first message, J1's `hello` (not `hello after the model went`).
    await tap(tester, await drawerRow(tester, 'hello', exact: true));
    await drawerClosed(tester);
    await waitFor(
      tester,
      anyText(_surfaceText),
      timeout: const Duration(seconds: 5),
    );
    if (anyText('needle in /files').evaluate().isNotEmpty) {
      throw StateError('the first conversation shows the grep row');
    }
  });

  pidroidTest('approval_from_notification', (tester) async {
    // In the background, pending approvals are notifications: Allow once from the shade answers
    // the card, and a tap on one opens the Inbox. Deny and Allow site for 1 hour map to their
    // answers in the JVM test ApprovalActionTest (their semantics: Rust approvals.rs), so the shade
    // is driven twice, not four times.
    await startApp(tester);
    await openNewConversation(tester);
    const allowed = '/files/journey/notified.md';
    var before = await callTool(tester, 'write', {
      'path': allowed,
      'content': 'from the shade',
    });
    await cardWith(tester, allowed);
    var away = _lifecycle.away;
    drive('home ; sleep 1 ; shade ; press Allow once ; back ; launch');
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

    const opened = '/files/journey/from-inbox.md';
    before = await callTool(tester, 'write', {
      'path': opened,
      'content': 'via the Inbox',
    });
    await cardWith(tester, opened);
    away = _lifecycle.away;
    drive('home ; sleep 1 ; shade ; tap ~PiDroid asks');
    await awayAndBack(tester, away);
    // The notification's route: the Inbox, with the card.
    final inboxCard = find.descendant(
      of: find.byType(InboxPage),
      matching: find.ancestor(
        of: anyText(opened),
        matching: find.byType(ApprovalCard),
      ),
    );
    await waitFor(tester, appBarTitle('Inbox'));
    await waitFor(tester, inboxCard);
    // The drawer marks the Inbox as the destination shown.
    await openDrawer(tester);
    final tab = tester
        .widget<NavigationDrawer>(find.byType(NavigationDrawer))
        .selectedIndex;
    if (tab != ShellTab.inbox.index) {
      throw StateError(
        'the notification opened destination $tab, not the Inbox',
      );
    }
    await tap(tester, inDrawer(find.text('Inbox')));
    await drawerClosed(tester);
    await answerCard(tester, inboxCard.first, 'Allow');
    await waitFor(tester, find.text('Nothing needs you.'));
    await goTo(tester, 'Chat');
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
    await openDrawer(tester);
    await tap(tester, listRow('Garden plans'));
    await drawerClosed(tester);
    await waitUntil(
      tester,
      () => _conv?.conversationId != id,
      'another conversation shown',
    );
    final away = _lifecycle.away;
    drive('home ; sleep 1 ; shade ; tap Journey reminder');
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
      'tap Show roots ; tap PiDroid test docs ; press USE THIS FOLDER ; press ALLOW',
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
    await waitToolFailed(tester, before);
    if (File('$_testdocs/meadow/new.txt').existsSync()) {
      throw StateError('the denied write happened');
    }
    await openSettings(tester, 'Folders');
    await waitFor(tester, find.text('/shared/testdocs'));
    await tap(tester, find.text('Forget'));
    await waitFor(tester, find.text('No folders added.'));
    await back(tester);
    await goTo(tester, 'Chat');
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
          _answers().length > before,
      'the forgotten folder refused',
      timeout: const Duration(seconds: 30),
    );
    final ask = find.ancestor(
      of: anyText('/shared'),
      matching: find.byType(ApprovalCard),
    );
    if (ask.evaluate().isNotEmpty) await answerCard(tester, ask.first, 'Deny');
    await waitToolFailed(tester, before);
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
      // Let the driver see this picker gone (it checks every ~0.7 s plus a tree read) before the
      // next one opens: the next opens in the same folder, so a check that saw it would tap the
      // same file again (seen 2026-12-03: the HEIC staged twice, plan.txt never).
      // Reliability beats the seconds: a stalled pick costs a ten-minute inactivity timeout.
      await Future<void>.delayed(const Duration(seconds: 5));
    }

    await pick(
      'Photos and videos',
      'sleep 2 ; tap ~Photo taken on ; press Done',
      1,
    );
    await pick(
      'Files',
      'sleep 2 ; tap Show roots ; tap Downloads ; sleep 2 ; pick photo-12mp.heic',
      2,
    );
    await pick(
      'Files',
      'sleep 2 ; tap Show roots ; tap Downloads ; sleep 2 ; pick plan.txt',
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

  pidroidTest('mcp_server_add_and_call', (tester) async {
    // J32: an MCP server added in Settings (the mock's `/mcp`, behind `http://mcp.test`, with a
    // bearer token): its read-only `echo` runs without asking, `add_note` asks on the card.
    const token = 'j32-token';
    await startApp(tester);
    await openSettings(tester, 'MCP servers');
    await addMcpServer(tester, 'mocktest', 'http://mcp.test/mcp', token: token);
    final tile = mcpTile('mocktest');
    await waitFor(
      tester,
      find.descendant(of: tile, matching: find.text('Connected · 2 tools')),
      timeout: const Duration(seconds: 60),
    );
    if (anyText(token).evaluate().isNotEmpty) {
      throw StateError('the token shows on the MCP servers page');
    }
    await tap(tester, tile);
    await tester.pump(
      const Duration(milliseconds: 400),
    ); // the route transition
    for (final (tool, line) in [
      ('echo', 'Runs without asking (the server marks it read-only)'),
      ('add_note', 'Asks first'),
    ]) {
      await waitFor(
        tester,
        find.descendant(
          of: find.byKey(ValueKey('tool:$tool')),
          matching: find.text(line),
        ),
      );
    }
    if (anyText(token).evaluate().isNotEmpty) {
      throw StateError('the token shows in the server view');
    }
    await settledBack(tester);
    await settledBack(tester);

    await openNewConversation(tester);
    var before = await callTool(tester, 'tool_search', {
      'query': 'mocktest note',
    });
    await answerWithoutCard(tester, before, 'Tool result');
    before = await callTool(tester, 'mcp__mocktest__echo', {
      'text': 'J32-ECHO',
    });
    await answerWithoutCard(tester, before, 'Tool result: J32-ECHO');
    before = await callTool(tester, 'mcp__mocktest__add_note', {
      'text': 'J32-NOTE',
    });
    final card = await cardWith(tester, 'add_note');
    for (final want in ['mocktest', '{"text":"J32-NOTE"}']) {
      await waitFor(
        tester,
        find.descendant(of: card, matching: anyText(want)),
        timeout: const Duration(seconds: 5),
      );
    }
    await allowOnce(tester, card);
    await waitAnswer(tester, before, 'Tool result: Noted: J32-NOTE');
    // Both calls reached the server, once each.
    before = _answers().length;
    await send(tester, 'pidroid-mcp-count');
    await waitAnswer(tester, before, 'MCP calls: 2');
    // The token is not in the model's request either.
    before = _answers().length;
    await send(tester, 'pidroid-probe:$token');
    await waitAnswer(tester, before, 'Probe missing');
    await goTo(tester, 'Inbox');
    await waitFor(tester, find.text('Nothing needs you.'));
  });

  pidroidTest('mcp_server_unreachable', (tester) async {
    // J33: a server that answers 503 shows as not reachable in Settings and files one Inbox
    // notice (no reason on it); turns still run; Delete removes it and dismisses the notice.
    const notice =
        'MCP server down is not reachable. See Settings › MCP servers.';
    await startApp(tester);
    await openSettings(tester, 'MCP servers');
    await addMcpServer(tester, 'down', 'http://mcp.test/mcp-down');
    await waitFor(
      tester,
      find.descendant(
        of: mcpTile('down'),
        matching: find.text('Not reachable:'),
      ),
      timeout: const Duration(seconds: 60),
    );
    await settledBack(tester);
    await goTo(tester, 'Inbox');
    await waitFor(tester, find.text(notice));

    await openNewConversation(tester);
    final before = _answers().length;
    await send(tester, 'Are you there?');
    await waitAnswer(tester, before, 'Hello there.');

    await openSettings(tester, 'MCP servers');
    await tap(tester, mcpTile('down'));
    await tester.pump(
      const Duration(milliseconds: 400),
    ); // the route transition
    await tap(tester, find.widgetWithText(OutlinedButton, 'Delete'));
    await tap(
      tester,
      find.descendant(
        of: find.byType(AlertDialog),
        matching: find.widgetWithText(FilledButton, 'Delete'),
      ),
    );
    await waitFor(tester, find.text('Add server'));
    await waitUntil(
      tester,
      () => mcpTile('down').evaluate().isEmpty,
      'the down tile gone',
      timeout: const Duration(seconds: 10),
    );
    await waitFor(tester, mcpTile('mocktest'));
    await settledBack(tester);
    // Deleting the server dismisses its notice, so the Inbox is empty again.
    await goTo(tester, 'Inbox');
    await waitFor(tester, find.text('Nothing needs you.'));
    if (find.text(notice).evaluate().isNotEmpty) {
      throw StateError('the notice of a deleted server is still in the Inbox');
    }
  });

  pidroidTest('prompt_template_use', (tester) async {
    // J34 (plan 2f Task 3): a prompt template the agent writes to /files/prompts shows in the
    // composer's `/` sheet; picked, it is a `Prompt: <name>` chip, and Send expands it with the
    // typed text as `$1`. The mock's `pidroid-probe-user:` finds the marker the template added
    // outside the typed marker; the transcript shows the label and the expansion.
    await startApp(tester);
    await openNewConversation(tester);
    const path = '/files/prompts/j34.md';
    final wrote = await callTool(tester, 'write', {
      'path': path,
      'content':
          '---\ndescription: Journey 34 prompt\nargument-hint: <marker>\n---\n'
          '\$1 (J34-EXPANDED)\n',
    });
    await answerCard(
      tester,
      await cardWith(tester, path),
      'Allow',
      scope: 'Once',
    );
    await waitAnswer(tester, wrote, 'Tool result:');
    await tap(tester, find.byTooltip('Prompts and skills'));
    await waitFor(tester, inSheet(find.text('Prompts')));
    await waitFor(
      tester,
      inSheet(find.text('Journey 34 prompt')),
      timeout: const Duration(seconds: 5),
    );
    await tap(tester, inSheet(find.text('j34')));
    await waitFor(
      tester,
      find.widgetWithText(InputChip, 'Prompt: j34'),
      timeout: const Duration(seconds: 5),
    );
    const typed = 'pidroid-probe-user:J34-EXPANDED';
    const expanded = '$typed (J34-EXPANDED)';
    final before = _answers().length;
    await send(tester, typed);
    await waitAnswer(tester, before, 'Probe found');
    await waitFor(
      tester,
      find.widgetWithText(Chip, 'Prompt: j34'),
      timeout: const Duration(seconds: 5),
    );
    await waitFor(
      tester,
      anyText(expanded),
      timeout: const Duration(seconds: 5),
    );
    final user = _conv!.items.lastWhere((i) => i.kind == UiItemKind.user);
    if (user.template != 'j34' || !user.text.contains(expanded)) {
      throw StateError('the user row is ${user.template}: ${user.text}');
    }
    if (find.widgetWithText(InputChip, 'Prompt: j34').evaluate().isNotEmpty) {
      throw StateError('the composer still holds the prompt');
    }
  });

  pidroidTest('conversation_save_markdown', (tester) async {
    // J35 (plan 2f Task 5): J34's conversation (it holds the `write` tool row) saved as Markdown
    // from the app bar's conversation menu to a file in the system save picker.
    await startApp(tester);
    await goTo(tester, 'Chat');
    final before = _newestMarkdown()?.path;
    await tap(tester, find.byTooltip('Conversation options'));
    final away = _lifecycle.away;
    drive('sleep 2 ; tap Show roots ; tap PiDroid test docs ; press SAVE');
    await tapAway(tester, find.text('Save as Markdown…'));
    await awayAndBack(tester, away);
    await waitFor(
      tester,
      find.textContaining('Saved '),
      timeout: const Duration(seconds: 30),
    );
    final saved = _newestMarkdown();
    if (saved == null || saved.path == before) {
      throw StateError('no new .md file in the picked folder');
    }
    final text = saved.readAsStringSync();
    final name = saved.uri.pathSegments.last;
    if (find.text('Saved $name').evaluate().isEmpty) {
      _log(
        'INFO conversation_save_markdown: the snackbar names another file than $name',
      );
    }
    for (final want in ['**Tool `write`**', 'J34-EXPANDED']) {
      if (!text.startsWith('# ') || !text.contains(want)) {
        throw StateError(
          '$name lacks $want: ${text.substring(0, text.length.clamp(0, 400))}',
        );
      }
    }
    _log('INFO conversation_save_markdown: ${text.length} characters in $name');
  });

  pidroidTest('pi_package_import', (tester) async {
    // J36 (plan 2f Task 8): a Pi package (.tgz) imported in Settings → Skills shows its
    // review: the package's name and version, its skill and prompt, and the ignored-parts
    // line (it has `extensions/`; `dist/` is not read). Import writes both (each `Imported`);
    // the skill is on, and the prompt is in the composer's `/` sheet.
    const skill = 'j36-skill';
    const prompt = 'j36-prompt';
    const skillMd =
        '---\nname: $skill\ndescription: Journey 36 skill.\n---\nBe thorough.\n';
    const promptMd =
        '---\ndescription: Journey 36 prompt\n---\nJ36 says \$1.\n';
    // In the shared Downloads: the document picker refuses PiDroid's own providers (F2).
    await _debug.invokeMethod<String>('download', {
      'name': 'j36-pack.tgz',
      'base64': base64Encode(
        storedTgz({
          'package/package.json': utf8.encode(
            '{"name":"@j36/pack","version":"1.0.0"}',
          ),
          'package/skills/$skill/SKILL.md': utf8.encode(skillMd),
          'package/prompts/$prompt.md': utf8.encode(promptMd),
          'package/dist/index.js': utf8.encode('export default 1;\n'),
          'package/extensions/x.ts': utf8.encode('export default {};\n'),
        }),
      ),
    });
    await startApp(tester);
    await openSettings(tester, 'Skills');
    await waitFor(tester, find.byType(SkillsPage));
    final away = _lifecycle.away;
    drive(
      'sleep 2 ; tap Show roots ; tap Downloads ; sleep 2 ; pick j36-pack.tgz',
    );
    await tapAway(tester, find.widgetWithText(TextButton, 'Import'));
    await awayAndBack(tester, away);
    final page = find.byType(PackageReviewPage);
    await waitFor(tester, page, timeout: const Duration(seconds: 30));
    await waitFor(
      tester,
      find.text('@j36/pack 1.0.0'),
      timeout: const Duration(seconds: 5),
    );
    await waitFor(
      tester,
      find.text(
        'This package also has extensions or themes. PiDroid imports only its skills and prompts.',
      ),
      timeout: const Duration(seconds: 5),
    );
    final skillCard = find.byKey(const ValueKey('package-skill:$skill'));
    final promptCard = find.byKey(const ValueKey('package-prompt:$prompt'));
    await waitFor(tester, skillCard, timeout: const Duration(seconds: 5));
    await waitFor(
      tester,
      find.descendant(of: skillCard, matching: find.text(skillMd)),
      timeout: const Duration(seconds: 5),
    );
    await jumpTo(tester, promptCard, page);
    await waitFor(
      tester,
      find.descendant(of: promptCard, matching: find.text(promptMd)),
      timeout: const Duration(seconds: 5),
    );
    if (find.text('Skipped').evaluate().isNotEmpty) {
      throw StateError('the review skipped items: ${shownTexts()}');
    }
    await tap(tester, find.widgetWithText(FilledButton, 'Import'));
    await waitFor(
      tester,
      find.widgetWithText(FilledButton, 'Done'),
      timeout: const Duration(seconds: 30),
    );
    // The prompt's card is on screen; the skill's is above it.
    tester
        .state<ScrollableState>(
          find.descendant(of: page, matching: find.byType(Scrollable)).first,
        )
        .position
        .jumpTo(0);
    await tester.pump(const Duration(milliseconds: 200));
    for (final card in [skillCard, promptCard]) {
      await jumpTo(tester, card, page);
      final imported = find.descendant(
        of: card,
        matching: find.text('Imported'),
      );
      if (imported.evaluate().isEmpty) {
        throw StateError('$card: not Imported: ${shownTexts()}');
      }
    }
    await tap(tester, find.widgetWithText(FilledButton, 'Done'));
    await waitUntil(
      tester,
      () => page.evaluate().isEmpty,
      'the package review closed',
    );
    await tester.pump(
      const Duration(milliseconds: 400),
    ); // the route transition
    await skillRowWithChip(tester, 'user/$skill', 'On');
    // Back to Settings (which has the drawer), then the composer's sheet.
    await back(tester);
    await openNewConversation(tester);
    await tap(tester, find.byTooltip('Prompts and skills'));
    await waitFor(tester, inSheet(find.text('Prompts')));
    await waitFor(
      tester,
      inSheet(find.text(prompt)),
      timeout: const Duration(seconds: 10),
    );
    Navigator.of(tester.element(find.byType(BottomSheet))).pop();
    await tester.pump(const Duration(milliseconds: 400));
  });

  // Plan 2g Task 15 and plan 2h: providers and sign-in (J37–J45). They run last before the
  // budget and export checks: J39 changes the default, J41 removes every built-in key, and
  // J45 signs out of both sign-in providers, leaving no built-in credential behind (export_restore's continuation assumes J41's
  // providers).

  pidroidTest('provider_second_builtin', (tester) async {
    // J37: a second built-in's key (row **B**); its model answers with the key in its own
    // header slot, and the stats line's badge is its name.
    final b = await journeyB();
    final (bName, bId) = (b.name, b.id);
    await startApp(tester);
    await openSettings(tester, 'Providers');
    await openProvider(tester, b.name);
    final field = find.widgetWithText(TextField, 'API key');
    await waitFor(tester, field, timeout: const Duration(seconds: 5));
    setText(tester, field, 'test-key');
    await tap(tester, find.widgetWithText(FilledButton, 'Save key'));
    await waitFor(tester, find.text('Key saved.'));
    await settledBack(tester); // the provider's page
    await settledBack(tester); // Providers
    await snackbarGone(tester);
    final model = (await listedModels(tester, bId)).first;
    final level = model.thinkingLevels.first;
    await openNewConversation(tester);
    _j37Conversation = _conv!.conversationId;
    await openModelPicker(tester);
    // B's group header (Rust text); the search by its name brings the group into the lazy list.
    setText(tester, inSheet(find.byType(TextField)), bName);
    await waitFor(
      tester,
      inSheet(find.byWidgetPredicate((w) => w is Text && w.data == bName)),
    );
    await pickModel(tester, model, level);
    await closeSheet(tester);
    await waitFor(
      tester,
      statsBadge(bName),
      timeout: const Duration(seconds: 10),
    );
    final before = _answers().length;
    await send(tester, 'hi');
    // The mock checked B's own header slot for `test-key`.
    await waitAnswer(tester, before, 'auth ok');
    await waitFor(tester, statsBadge(bName));
  });

  pidroidTest('provider_custom_keyless', (tester) async {
    // J38: a keyless custom provider on the local network; Fetch models lists the server's ids
    // (one refused), two are added, and a conversation on one is answered with no key. The
    // fetch and the turn both count against the budget (C16: the route exists from Save).
    await startApp(tester);
    final before = (await budgetRequests(tester)).used;
    await openSettings(tester, 'Providers');
    await addCustomProvider(tester, 'lan', fetch: true);
    await settledBack(tester); // lan's page
    await settledBack(tester); // Providers
    await snackbarGone(tester);
    final model = (await listedModels(
      tester,
      'custom-lan',
    )).firstWhere((m) => m.id == 'lan-a');
    await openNewConversation(tester);
    await openModelPicker(tester);
    await pickModel(tester, model, model.thinkingLevels.first);
    await closeSheet(tester);
    await waitFor(
      tester,
      statsBadge('lan'),
      timeout: const Duration(seconds: 10),
    );
    final answers = _answers().length;
    await send(tester, 'hello lan');
    await waitAnswer(tester, answers, 'auth none');
    final after = (await budgetRequests(tester)).used;
    if (after < before + 2) {
      throw StateError('Budgets counted $before, then $after requests');
    }
  });

  pidroidTest('provider_no_fallback', (tester) async {
    // J39 (preflight P4 revised): the provider J37 keyed loses its key; its conversation never
    // falls back: Send asks for another model. Then the default's provider is deleted: a new
    // conversation asks too.
    final b = await journeyB();
    final a = (await aModels()).first;
    await startApp(tester);
    await openSettings(tester, 'Providers');
    await openProvider(tester, b.name);
    await removeBuiltinKey(tester);
    await settledBack(tester); // the provider's page
    await settledBack(tester); // Providers
    await snackbarGone(tester);
    final id = _j37Conversation;
    if (id == null) throw StateError('J37 made no conversation');
    await openDrawer(tester);
    await tap(tester, await drawerRow(tester, 'hi', exact: true));
    await waitUntil(
      tester,
      () => _conv?.conversationId == id,
      "J37's conversation shown",
    );
    await drawerClosed(tester);
    final before = _answers().length;
    await send(tester, 'hello without the key');
    await waitFor(
      tester,
      inSheet(
        find.text(
          "This conversation's provider has no key. Add one in Settings → Providers, or "
          'choose another model.',
        ),
      ),
    );
    await pickModel(tester, a, a.thinkingLevels.first);
    await tap(tester, inSheet(find.widgetWithText(FilledButton, 'Continue')));
    await waitAnswer(tester, before, 'auth ok');
    // The default on J38's `lan-a`, then `lan` deleted.
    final lanA = (await listedModels(
      tester,
      'custom-lan',
    )).firstWhere((m) => m.id == 'lan-a');
    await goTo(tester, 'Settings');
    final tile = find.ancestor(
      of: find.text('Default model'),
      matching: find.byType(ListTile),
    );
    // Settings is still scrolled from J39's Providers tap: the tile is above the screen.
    await scrollTo(tester, tile, find.byType(SettingsPage));
    await tap(tester, tile);
    await pickModel(tester, lanA, lanA.thinkingLevels.first);
    await closeSheet(tester);
    await waitFor(
      tester,
      find.descendant(of: tile, matching: find.text('lan')),
    );
    await openSettings(tester, 'Providers');
    await openProvider(tester, 'lan');
    await deleteCustomProvider(tester);
    await settledBack(tester); // Providers
    await snackbarGone(tester);
    await openDrawer(tester);
    final shown = _conv?.conversationId;
    await tap(tester, inDrawer(find.text('New conversation')));
    await waitFor(
      tester,
      inSheet(
        find.text("The default model's provider was removed; choose another"),
      ),
    );
    // An **A** model as the default again (`Also make this the default`, on), for the
    // journeys after this one.
    await pickModel(tester, a, a.thinkingLevels.first);
    await tap(tester, inSheet(find.widgetWithText(FilledButton, 'Continue')));
    await waitUntil(
      tester,
      () => _conv != null && _conv!.conversationId != shown,
      'the new conversation shown',
    );
    await drawerClosed(tester);
  });

  pidroidTest('provider_custom_rules', (tester) async {
    // J40: the custom provider save rules, each refusal Rust's text under the form: a plain
    // http URL needs the local network; a widened model id is accepted and shown; a built-in's
    // server is taken (C3).
    final a = (await journeyRows(RustGateway())).a;
    await startApp(tester);
    await openSettings(tester, 'Providers');
    await startCustomProvider(tester, 'rules', 'http://llm.test/v1');
    await setSwitch(tester, 'On my local network', false);
    await tap(tester, find.widgetWithText(FilledButton, 'Save'));
    await waitFor(
      tester,
      find.text('A plain http URL needs On my local network'),
    );
    await setSwitch(tester, 'On my local network', true);
    await addModelId(tester, 'library/llava@q4');
    await saveProvider(tester);
    await waitFor(tester, find.text('library/llava@q4'));
    setText(
      tester,
      find.widgetWithText(TextField, 'Base URL'),
      'https://${a.originHost}/v1',
    );
    await snackbarGone(tester);
    await tap(tester, find.widgetWithText(FilledButton, 'Save'));
    await waitFor(
      tester,
      find.text(
        '${a.name} already uses this server; use it, or change the URL',
      ),
    );
    // `rules` holds the mock's origin: deleted, so J41's `lan` can have it.
    await deleteCustomProvider(tester);
    await settledBack(tester); // Providers
  });

  pidroidTest('provider_custom_only', (tester) async {
    // J41 (C21): no built-in key at all, only the keyless custom provider `lan`: the app
    // still runs and answers, and nothing but `lan` names a provider (the built-in rows on
    // the Providers screen aside). The harness has no data reset short of a reinstall, so the
    // journey removes every built-in key (J1's **A**; J39 removed **B**'s) instead of a fresh
    // install. `lan` is added first: Fetch models needs the runtime running.
    final g = RustGateway();
    await startApp(tester);
    await openSettings(tester, 'Providers');
    await addCustomProvider(tester, 'lan', fetch: true);
    await settledBack(tester); // lan's page
    for (final p in await g.providers()) {
      if (p.kind == 'builtin' && p.hasKey) {
        await openProvider(tester, p.name);
        await removeBuiltinKey(tester);
        await settledBack(tester);
      } else if (p.kind == 'custom' && p.name != 'lan') {
        await openProvider(tester, p.name);
        await deleteCustomProvider(tester);
      }
    }
    final rows = await g.providers();
    final keyed = [
      for (final p in rows)
        if (p.hasKey || (p.kind == 'custom' && p.name != 'lan')) p.name,
    ];
    if (keyed.isNotEmpty) throw StateError('still set up: $keyed');
    final builtins = [
      for (final p in rows)
        if (p.kind == 'builtin') p.name,
    ];
    // Providers: `lan` under Custom; the built-in rows keep their own names. The list is
    // longer than the screen: each row is scrolled to (from the list's start).
    await scrollTo(
      tester,
      find.descendant(
        of: find.byType(ProvidersPage),
        matching: find.widgetWithText(ListTile, 'lan'),
      ),
      find.byType(ProvidersPage),
    );
    await scrollTo(
      tester,
      find.descendant(
        of: find.byType(ProvidersPage),
        matching: find.widgetWithText(ListTile, builtins.first),
      ),
      find.byType(ProvidersPage),
    );
    await settledBack(tester); // Providers
    await snackbarGone(tester);
    final lanA = (await listedModels(
      tester,
      'custom-lan',
    )).firstWhere((m) => m.id == 'lan-a');
    // The picker lists the usable providers' models only: `lan`'s, once the removals reached
    // the runtime.
    var other = <String>[];
    for (var i = 0; ; i++) {
      other = [
        for (final m in await g.models())
          if (m.provider != 'custom-lan') '${m.provider}/${m.id}',
      ];
      if (other.isEmpty) break;
      if (i == 50) throw StateError('models of others listed: $other');
      await tester.pump(const Duration(milliseconds: 200));
    }
    // The default's provider has no key now: a new conversation asks; the picker lists `lan`.
    await openDrawer(tester);
    final shown = _conv?.conversationId;
    await tap(tester, inDrawer(find.text('New conversation')));
    await waitFor(
      tester,
      inSheet(find.byWidgetPredicate((w) => w is Text && w.data == 'lan')),
    );
    showsNoName(find.byType(BottomSheet), builtins, 'the picker');
    await pickModel(tester, lanA, lanA.thinkingLevels.first);
    await tap(tester, inSheet(find.widgetWithText(FilledButton, 'Continue')));
    await waitUntil(
      tester,
      () => _conv != null && _conv!.conversationId != shown,
      'the new conversation shown',
    );
    await drawerClosed(tester);
    final before = _answers().length;
    await send(tester, 'hello, only lan');
    await waitAnswer(tester, before, 'auth none');
    await waitFor(tester, statsBadge('lan'));
    showsNoName(find.byType(ConversationPage), builtins, 'Chat');
    await goTo(tester, 'Settings');
    final tile = find.ancestor(
      of: find.text('Default model'),
      matching: find.byType(ListTile),
    );
    // Settings is still scrolled from J41's Providers tap: the tile is above the screen.
    await scrollTo(tester, tile, find.byType(SettingsPage));
    await waitFor(
      tester,
      find.descendant(of: tile, matching: find.text('lan')),
    );
    showsNoName(find.byType(SettingsPage), builtins, 'Settings');
  });

  pidroidTest('sign_in_openrouter', (tester) async {
    // J42: sign in with OpenRouter in the browser (a Custom Tab on the mock's `/auth` page,
    // rewritten to the test-support server in the debug build), back through `Return to
    // PiDroid`; a turn on an OpenRouter model answers with the key the exchange made. J45 signs
    // out of both providers.
    final g = RustGateway();
    final row = (await g.providers()).firstWhere((p) => p.id == 'openrouter');
    final name = row.name;
    await startApp(tester);
    await openSettings(tester, 'Providers');
    await openProvider(tester, name);
    final away = _lifecycle.away;
    // The browser's own screens: Chrome's first-run buttons when they show, the mock's
    // `Allow`, then the listener's success page and its link back to the app. The page's links
    // by keyboard (`press`): Chrome reports a web node's bounds in CSS pixels from the web
    // view's corner, so a tap at them misses (seen on the emulator 2026-12-07).
    drive(
      'tap? Use without an account ; tap? No thanks ; tap? Accept & continue ; '
      'press Allow ; expect PiDroid is signed in to $name. You can close this tab. ; '
      'press Return to PiDroid',
    );
    // The waiting sheet's progress never settles: frames are pumped by time from here on.
    await tapAway(tester, find.widgetWithText(ListTile, 'Sign in with $name'));
    await awayAndBack(tester, away, timeout: const Duration(seconds: 180));
    await waitFor(
      tester,
      find.text('Signed in to $name.'),
      timeout: const Duration(seconds: 30),
    );
    await waitFor(
      tester,
      find.descendant(
        of: find.widgetWithText(ListTile, 'Sign in with $name'),
        matching: find.text('Signed in'),
      ),
    );
    await snackbarGone(tester);
    await settledBack(tester); // the provider's page
    await settledBack(tester); // Providers
    final model = (await listedModels(tester, row.id)).first;
    await openNewConversation(tester);
    await openModelPicker(tester);
    await pickModel(tester, model, model.thinkingLevels.first);
    await closeSheet(tester);
    await waitFor(
      tester,
      statsBadge(name),
      timeout: const Duration(seconds: 10),
    );
    _j42Conversation = _conv!.conversationId;
    final before = _answers().length;
    await send(tester, 'hello openrouter');
    // The mock checked the key its `/api/v1/auth/keys` exchange issued.
    await waitAnswer(tester, before, 'auth ok');
  });

  pidroidTest('sign_in_chatgpt', (tester) async {
    // J43: sign in with ChatGPT. The first attempt is cancelled from the waiting sheet (the
    // browser is sent Back first): the cancel frees port 1455, so the second start binds it
    // again. The second attempt goes through the browser; a turn on an OpenAI model answers
    // with the access token the mock issued.
    final g = RustGateway();
    final row = (await g.providers()).firstWhere((p) => p.id == 'openai');
    final name = row.name;
    await startApp(tester);
    await openSettings(tester, 'Providers');
    await openProvider(tester, name);
    var away = _lifecycle.away;
    drive('expect Allow ; back');
    await tapAway(
      tester,
      find.widgetWithText(ListTile, 'Sign in with ChatGPT'),
    );
    await awayAndBack(tester, away);
    await waitFor(tester, find.text('Waiting for $name in your browser…'));
    await tap(tester, find.widgetWithText(TextButton, 'Cancel'));
    await waitFor(tester, find.text('Sign-in cancelled.'));
    await snackbarGone(tester);
    await signInWithChatGpt(tester, name);
    await settledBack(tester); // the provider's page
    await settledBack(tester); // Providers
    final model = (await listedModels(tester, row.id)).first;
    await openNewConversation(tester);
    _j43Conversation = _conv!.conversationId;
    await openModelPicker(tester);
    await pickModel(tester, model, model.thinkingLevels.first);
    await closeSheet(tester);
    await waitFor(
      tester,
      statsBadge(name),
      timeout: const Duration(seconds: 10),
    );
    final before = _answers().length;
    await send(tester, 'hello chatgpt');
    await waitAnswer(tester, before, 'auth ok');
  });

  pidroidTest('sign_in_expired_again', (tester) async {
    // J44: a sign-in whose access token is already due (`expires_in` 60 is inside the five
    // minute margin) and whose refresh the server refuses (`invalid_grant`): the turn fails with
    // `sign_in_expired`, the runtime drops the provider at its next input, so Send opens the
    // required picker with the sign-in reason, and OpenAI's status reads `Sign in again`.
    // Signing in again (the same method: no replace dialog) restores it.
    final g = RustGateway();
    final row = (await g.providers()).firstWhere((p) => p.id == 'openai');
    final name = row.name;
    final id = _j43Conversation;
    if (id == null) throw StateError('J43 made no conversation');
    await startApp(tester);
    await openSettings(tester, 'Providers');
    await openProvider(tester, name);
    await mockArmOAuth('expires_in', expiresIn: 60);
    await signInWithChatGpt(tester, name);
    await settledBack(tester); // the provider's page
    await settledBack(tester); // Providers
    await mockArmOAuth('invalid_grant');
    await openConversationById(tester, id, 'hello chatgpt');
    final before = _answers().length;
    await send(tester, 'hello expired');
    // The refused request's text (Rust's `sign_in_expired`) in the failed run.
    await waitFor(
      tester,
      find.textContaining(
        'needs you to sign in again in Settings → Providers.',
      ),
      timeout: const Duration(seconds: 60),
    );
    await send(tester, 'hello again');
    await waitFor(
      tester,
      inSheet(
        find.text("This conversation's provider needs you to sign in again."),
      ),
    );
    await cancelRequiredPicker(tester);
    await openSettings(tester, 'Providers');
    // The list builds only the rows on screen: OpenAI is below the first screenful.
    final providers = find.byType(ProvidersPage);
    final tile = find.descendant(
      of: providers,
      matching: find.widgetWithText(ListTile, name),
    );
    await waitFor(tester, providers, timeout: const Duration(seconds: 5));
    await scrollTo(tester, tile, providers);
    await waitFor(
      tester,
      find.descendant(of: tile, matching: find.text('Sign in again')),
    );
    await openProvider(tester, name);
    await waitFor(
      tester,
      find.descendant(
        of: find.widgetWithText(ListTile, 'Sign in with ChatGPT'),
        matching: find.text('Sign in again'),
      ),
    );
    // Later sign-ins last an hour again.
    await mockArmOAuth('expires_in', expiresIn: 3600);
    await signInWithChatGpt(tester, name);
    await settledBack(tester); // the provider's page
    await settledBack(tester); // Providers
    await openConversationById(tester, id, 'hello chatgpt');
    await send(tester, 'hello renewed');
    await waitAnswer(tester, before, 'auth ok');
  });

  pidroidTest('sign_out_both', (tester) async {
    // J45: signs out of both sign-in providers, so no built-in credential is left for the
    // export check; J42's and J43's conversations ask for another model.
    final g = RustGateway();
    final rows = await g.providers();
    final names = [
      (rows.firstWhere((p) => p.id == 'openrouter').name, true),
      (rows.firstWhere((p) => p.id == 'openai').name, false),
    ];
    await startApp(tester);
    await openSettings(tester, 'Providers');
    for (final (name, extra) in names) {
      await openProvider(tester, name);
      await tap(tester, find.widgetWithText(OutlinedButton, 'Sign out'));
      final dialog = find.byType(AlertDialog);
      await waitFor(
        tester,
        find.descendant(
          of: dialog,
          matching: find.textContaining('Sign out of $name?'),
        ),
      );
      final line = find.descendant(
        of: dialog,
        matching: find.textContaining('delete it at openrouter.ai/keys'),
      );
      if ((line.evaluate().isNotEmpty) != extra) {
        throw StateError(
          'the $name dialog ${extra ? 'lacks' : 'holds'} the key line',
        );
      }
      await tap(
        tester,
        find.descendant(
          of: dialog,
          matching: find.widgetWithText(FilledButton, 'Sign out'),
        ),
      );
      await waitFor(tester, find.text('Signed out of $name.'));
      await settledBack(tester); // the provider's page
      await snackbarGone(tester);
    }
    for (final (name, _) in names) {
      await waitFor(
        tester,
        find.descendant(
          of: find.widgetWithText(ListTile, name),
          matching: find.text('No key'),
        ),
      );
    }
    await settledBack(tester); // Providers: Settings has the drawer
    for (final (id, title) in [
      (_j42Conversation, 'hello openrouter'),
      (_j43Conversation, 'hello chatgpt'),
    ]) {
      if (id == null) throw StateError('no conversation for "$title"');
      await openConversationById(tester, id, title);
      await send(tester, 'hello signed out');
      await waitFor(
        tester,
        inSheet(
          find.text(
            "This conversation's provider has no key. Add one in Settings → Providers, or "
            'choose another model.',
          ),
        ),
      );
      await cancelRequiredPicker(tester);
    }
  });

  pidroidTest('budget_counts_requests', (tester) async {
    // Every journey's model requests count against the day's budget (limit 500 from
    // `budget_roundtrip`).
    await startApp(tester);
    final (:used, :line) = await budgetRequests(tester);
    if (used < 20 || !line.contains('500')) {
      throw StateError('Budgets reads "$line"');
    }
  });

  pidroidTest('export_restore', (tester) async {
    // Settings → Backup: export to a file in the system save picker, change the instructions,
    // then restore that file: the native restore screen replaces the data and relaunches the
    // app, and the continuation ([exportRestoreContinued]) finds the old instructions.
    await startApp(tester);
    await openSettings(tester, 'Backup');
    var away = _lifecycle.away;
    drive('sleep 2 ; tap Show roots ; tap PiDroid test docs ; press SAVE');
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
      'sleep 3 ; tap Show roots ; tap PiDroid test docs ; pick pidroid-backup.age ; sleep 3 ; '
      'passphrase $_backupPass ; focus Replace all data ; key enter',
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

/// `export_restore` after the restore relaunched the app: the core runs again (after J41 on
/// the keyless custom provider `lan` alone, which the backup holds), and the data is the backup's (the instructions from before the export, the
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
  await openDrawer(tester);
  // The list is long by now: scroll down to the row (Rust lists it too).
  final titles = (await RustGateway().conversations().first).map(
    (c) => c.title,
  );
  if (!titles.contains('Garden plans')) {
    throw StateError('the restored list has no "Garden plans": $titles');
  }
  final list = find.descendant(
    of: find.byType(ShellDrawer),
    matching: find.byType(ListView),
  );
  for (var i = 0; listRow('Garden plans').evaluate().isEmpty; i++) {
    if (i == 15) throw StateError('no "Garden plans" row after scrolling');
    await tester.drag(list.first, const Offset(0, -300));
    await tester.pump(const Duration(milliseconds: 300));
  }
}
