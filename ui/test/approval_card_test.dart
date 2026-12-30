import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/approval_card.dart';
import 'package:pidroid/trusted/arming.dart';
import 'package:pidroid/trusted/choice_picker.dart';
import 'package:pidroid/trusted/trusted_frame.dart';

import 'chat_fixtures.dart';
import 'fake_host.dart';

typedef Answer = Future<void> Function(
  bool allow,
  UiScope scope,
  UiReach reach,
);

typedef Pick = Future<void> Function(UiScope scope, List<String> ids);
typedef ReadText = Future<UiEntryText> Function(String field, int offset);

Future<void> pumpCard(
  WidgetTester tester,
  UiApproval approval, {
  Answer? onAnswer,
  Pick? onPick,
  ReadText? onText,
  Size size = const Size(400, 700),
  FakeHost? host,
  bool arm = true,
}) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    MaterialApp(
      theme: ThemeData(colorSchemeSeed: Colors.indigo),
      home: Scaffold(
        body: SingleChildScrollView(
          padding: const EdgeInsets.all(12),
          child: ApprovalCard(
            approval: approval,
            host: host ?? FakeHost(),
            onAnswer: onAnswer ?? (_, _, _) async {},
            onPick: onPick ?? (_, _) async {},
            onText: onText ?? noText,
          ),
        ),
      ),
    ),
  );
  await tester.pumpAndSettle();
  // Past the arming delay (W3 C2), unless the test is about it.
  if (arm) await armed(tester);
}

/// Waits out [Arming.delay] and one frame.
Future<void> armed(WidgetTester tester) async {
  await tester.pump(Arming.delay);
  await tester.pumpAndSettle();
}

Finder inCard(Finder f) =>
    find.descendant(of: find.byType(ApprovalCard), matching: f);

FilledButton allowButton(WidgetTester tester) =>
    tester.widget<FilledButton>(find.widgetWithText(FilledButton, 'Allow'));

OutlinedButton denyButton(WidgetTester tester) =>
    tester.widget<OutlinedButton>(find.widgetWithText(OutlinedButton, 'Deny'));

/// The scope chips' keys (P15), by scope.
const scopeKeys = {
  UiScope.once: 'scope-once',
  UiScope.thisConversation: 'scope-conversation',
  UiScope.oneHour: 'scope-1h',
  UiScope.always: 'scope-always',
};

/// The card's scope chip for [scope].
ChoiceChip scopeChip(WidgetTester tester, UiScope scope) =>
    tester.widget<ChoiceChip>(find.byKey(ValueKey(scopeKeys[scope]!)));

/// The scopes whose chips show selected.
Set<UiScope> selectedScopes(WidgetTester tester) => {
  for (final MapEntry(key: scope, value: key) in scopeKeys.entries)
    if (find.byKey(ValueKey(key)).evaluate().isNotEmpty &&
        scopeChip(tester, scope).selected)
      scope,
};

/// The design's scope help lines ("Card copy"), word for word.
const scopeHelp = {
  UiScope.once: 'Only for this request.',
  UiScope.thisConversation: 'For this conversation, until you revoke it.',
  UiScope.oneHour: 'For this conversation, for one hour.',
  UiScope.always: 'In every conversation, until you revoke it.',
};

const lastingNote =
    'This covers every kind of request that can change things at this address, '
    'not only this one, except those asked about on their own cards.';

const pickerFooter =
    'What it reads is sent to your model provider. To remove access you already '
    'gave, use Settings → Permissions.';

/// [a] as Rust sends it with [lastingNote] set.
UiApproval withLastingNote(UiApproval a, String? note) => UiApproval(
  id: a.id,
  taskId: a.taskId,
  tool: a.tool,
  what: a.what,
  whatTool: a.whatTool,
  whatToolAt: a.whatToolAt,
  whatHost: a.whatHost,
  whatHostAt: a.whatHostAt,
  fields: a.fields,
  agentSays: a.agentSays,
  createdMs: a.createdMs,
  onceAllowed: a.onceAllowed,
  conversationAllowed: a.conversationAllowed,
  alwaysAllowed: a.alwaysAllowed,
  siteAllowed: a.siteAllowed,
  localNetwork: a.localNetwork,
  domain: a.domain,
  usesKeys: a.usesKeys,
  keysNote: a.keysNote,
  lastingNote: note,
  choicesTitle: a.choicesTitle,
  choices: a.choices,
  covered: a.covered,
  maxPick: a.maxPick,
);

/// [a] with Rust's [note] lines.
UiApproval withNote(UiApproval a, List<String> note) => UiApproval(
  id: a.id,
  taskId: a.taskId,
  tool: a.tool,
  what: a.what,
  whatTool: a.whatTool,
  whatToolAt: a.whatToolAt,
  whatHost: a.whatHost,
  whatHostAt: a.whatHostAt,
  fields: a.fields,
  agentSays: a.agentSays,
  note: note,
  createdMs: a.createdMs,
  onceAllowed: a.onceAllowed,
  conversationAllowed: a.conversationAllowed,
  alwaysAllowed: a.alwaysAllowed,
  siteAllowed: a.siteAllowed,
  localNetwork: a.localNetwork,
  domain: a.domain,
  usesKeys: a.usesKeys,
  choices: a.choices,
  covered: a.covered,
  maxPick: a.maxPick,
);

/// A picker card (Phase 6a Task 7's test source), as Rust sends it: item 1 already allowed,
/// item 2 preselected, and an item whose device-written title reads like a button.
UiApproval pickerApproval({
  String id = 'apr_pick',
  String? title = 'Items it may read',
  List<UiChoice> choices = const [
    UiChoice(id: '2', title: 'Beta', ticked: true),
    UiChoice(id: '3', title: 'Allow all', ticked: false),
  ],
  List<UiCovered> covered = const [
    UiCovered(id: '1', title: 'Alpha · Work', scope: 'Allowed · Always'),
  ],
  int maxPick = 5,
}) => UiApproval(
  id: id,
  taskId: 'task_pick',
  tool: 'items',
  what: 'items wants to read test items',
  whatTool: 'items',
  whatToolAt: 0,
  whatHostAt: 0,
  fields: const [],
  createdMs: 1764200000000,
  onceAllowed: true,
  conversationAllowed: true,
  alwaysAllowed: true,
  siteAllowed: false,
  localNetwork: false,
  usesKeys: const [],
  choicesTitle: title,
  choices: choices,
  covered: covered,
  maxPick: maxPick,
);

/// The picker's row for [title].
CheckboxListTile pickerRow(WidgetTester tester, String title) =>
    tester.widget<CheckboxListTile>(
      find.ancestor(
        of: find.text(title),
        matching: find.byType(CheckboxListTile),
      ),
    );

/// How a span of the card's line is set: plain, the tool as code, or the host bold.
enum Look { plain, code, bold }

/// The spans of the card's line, and how each is set.
List<(String, Look)> whatSpans(WidgetTester tester, String what) {
  final text = tester.widget<Text>(inCard(find.text(what)));
  final spans = <(String, Look)>[];
  text.textSpan!.visitChildren((s) {
    if (s is TextSpan && s.text != null) {
      final look = s.style?.fontFamily == 'monospace'
          ? Look.code
          : s.style?.fontWeight == FontWeight.bold
          ? Look.bold
          : Look.plain;
      spans.add((s.text!, look));
    }
    return true;
  });
  return spans;
}

const googleWhat = 'web_fetch wants to open a page on www.google.com';
const localWhat =
    'web_fetch wants to open a page on a device on your local network: '
    '192.168.1.10';

void main() {
  testWidgets('card_fields_and_agent_says', (tester) async {
    await pumpCard(tester, fsApproval());
    expect(inCard(find.byType(TrustedFrame)), findsOneWidget);
    expect(inCard(find.text('PiDroid asks')), findsOneWidget);
    const what = 'write wants to write files at /files/notes.md';
    expect(inCard(find.text(what)), findsOneWidget);
    // One line says it all: no tool, capability or field rows.
    expect(inCard(find.textContaining('Tool:')), findsNothing);
    expect(inCard(find.textContaining('fs:/files')), findsNothing);
    expect(inCard(find.byType(SelectableText)), findsNothing);
    expect(inCard(find.text('The agent says')), findsOneWidget);
    final says = inCard(
      find.text('I am saving the meeting notes you dictated.'),
    );
    expect(says, findsOneWidget);
    // Set apart as the agent's words: italic, in its own inset.
    expect(tester.widget<Text>(says).style?.fontStyle, FontStyle.italic);
    expect(
      find.ancestor(
        of: says,
        matching: find.byKey(const ValueKey('agent-says')),
      ),
      findsOneWidget,
    );
    // The agent's text comes after Rust's line.
    expect(
      tester.getTopLeft(find.text('The agent says')).dy,
      greaterThan(tester.getTopLeft(find.text(what)).dy),
    );
    await expectLater(
      find.byType(ApprovalCard),
      matchesGoldenFile('goldens/approval_card_fs.png'),
    );
  });

  testWidgets('card_shows_full_url_once', (tester) async {
    final approval = netApproval();
    await pumpCard(tester, approval, size: const Size(400, 2700));
    // The host is bold in the line; the URL is the one detail, whole, monospace, unlabelled.
    expect(whatSpans(tester, approval.what), [
      ('fetch', Look.code),
      (' wants to open a page on ', Look.plain),
      (evilHost, Look.bold),
    ]);
    final selectable = inCard(find.byType(SelectableText));
    expect(selectable, findsOneWidget);
    final url = tester.widget<SelectableText>(selectable);
    expect(url.data, longUrl);
    expect(url.maxLines, isNull);
    expect(url.style?.fontFamily, 'monospace');
    expect(inCard(find.text('url')), findsNothing);
    expect(
      tester.getTopLeft(selectable).dy,
      greaterThan(tester.getTopLeft(find.text(approval.what)).dy),
    );
    for (final t in tester.widgetList<Text>(inCard(find.byType(Text)))) {
      expect(t.overflow, isNot(TextOverflow.ellipsis));
      expect(t.maxLines, isNull);
    }
    expect(find.text(longUrl), findsOneWidget);
    await expectLater(
      find.byType(ApprovalCard),
      matchesGoldenFile('goldens/approval_card_net_long.png'),
    );
  });

  // The owner's complaint: the domain four times, the URL twice. Now one line and the URL once.
  testWidgets('web_card_what_line_and_url_once', (tester) async {
    await pumpCard(tester, googleApproval(), size: const Size(400, 900));
    expect(inCard(find.text(googleWhat)), findsOneWidget);
    expect(inCard(find.textContaining(googleUrl)), findsOneWidget);
    expect(inCard(find.textContaining('www.google.com')), findsNWidgets(2));
    for (final gone in ['net:', 'Tool:', 'origin', 'method']) {
      expect(inCard(find.textContaining(gone)), findsNothing, reason: gone);
    }
    await expectLater(
      find.byType(ApprovalCard),
      matchesGoldenFile('goldens/approval_card_web.png'),
    );
  });

  // Preflight P19: the bold part is where Rust puts it, not the first text that matches.
  testWidgets('host_bold_at_rust_position', (tester) async {
    await pumpCard(
      tester,
      pageApproval(
        id: 'apr_nas',
        tool: 'nas',
        url: 'http://nas/',
        localNetwork: true,
      ),
    );
    const what =
        'nas wants to open a page on a device on your local network: nas';
    expect(whatSpans(tester, what), [
      ('nas', Look.code),
      (' wants to open a page on a device on your local network: ', Look.plain),
      ('nas', Look.bold),
    ]);
  });

  // Task 6 review, Important 1: the tool's name is the caller's, so it is set apart as code
  // where Rust places it, never read as the start of Rust's sentence.
  testWidgets('tool_name_set_apart_as_code', (tester) async {
    await pumpCard(tester, googleApproval());
    expect(whatSpans(tester, googleWhat), [
      ('web_fetch', Look.code),
      (' wants to open a page on ', Look.plain),
      ('www.google.com', Look.bold),
    ]);
    await pumpCard(tester, fsApproval());
    expect(whatSpans(tester, 'write wants to write files at /files/notes.md'), [
      ('write', Look.code),
      (' wants to write files at /files/notes.md', Look.plain),
    ]);
  });

  // A place that does not hold its text is ignored: that part shows plain, never searched for.
  testWidgets('bad_positions_show_plain', (tester) async {
    final good = googleApproval();
    UiApproval at({int? tool, int? host}) => UiApproval(
      id: good.id,
      taskId: good.taskId,
      tool: good.tool,
      what: good.what,
      whatTool: good.whatTool,
      whatToolAt: tool ?? good.whatToolAt,
      whatHost: good.whatHost,
      whatHostAt: host ?? good.whatHostAt,
      fields: good.fields,
      createdMs: good.createdMs,
      onceAllowed: true,
      conversationAllowed: good.conversationAllowed,
      alwaysAllowed: good.alwaysAllowed,
      siteAllowed: true,
      localNetwork: false,
      domain: good.domain,
      usesKeys: good.usesKeys,
      choicesTitle: good.choicesTitle,
      choices: good.choices,
      covered: good.covered,
      maxPick: good.maxPick,
    );
    await pumpCard(tester, at(tool: 3, host: 999));
    expect(whatSpans(tester, googleWhat), [(googleWhat, Look.plain)]);
    await pumpCard(tester, fsApproval());
    await pumpCard(tester, at(host: 1));
    expect(whatSpans(tester, googleWhat), [
      ('web_fetch', Look.code),
      (' wants to open a page on www.google.com', Look.plain),
    ]);
  });

  testWidgets('field_values_ltr_isolated', (tester) async {
    // Under a right-to-left app, the line and each value are still left-to-right paragraphs.
    await tester.pumpWidget(
      MaterialApp(
        home: Directionality(
          textDirection: TextDirection.rtl,
          child: Scaffold(
            body: SingleChildScrollView(
              child: ApprovalCard(
                approval: netApproval(),
                host: FakeHost(),
                onAnswer: (_, _, _) async {},
                onPick: (_, _) async {},
                onText: noText,
              ),
            ),
          ),
        ),
      ),
    );
    for (final e in find.byType(SelectableText).evaluate()) {
      expect(Directionality.of(e), TextDirection.ltr);
    }
    expect(find.byType(SelectableText), findsWidgets);
    expect(
      Directionality.of(tester.element(find.text(netApproval().what))),
      TextDirection.ltr,
    );
  });

  testWidgets('page_card_buttons', (tester) async {
    await pumpCard(tester, googleApproval(), size: const Size(320, 1200));
    expect(tester.takeException(), isNull);
    expect(find.widgetWithText(OutlinedButton, 'Deny'), findsOneWidget);
    for (final label in [
      'Allow page',
      'Allow site',
      'Allow site and subdomains',
    ]) {
      expect(inCard(find.text(label)), findsOneWidget, reason: label);
      expect(
        find.ancestor(of: find.text(label), matching: find.byType(Wrap)),
        findsOneWidget,
        reason: label,
      );
    }
    expect(inCard(find.text('Allow')), findsNothing);
    expect(inCard(find.text('Allow once')), findsNothing);
    expect(
      inCard(
        find.text(
          'Site options allow any request, not just this page. '
          '"And subdomains" covers all of google.com.',
        ),
      ),
      findsOneWidget,
    );
  });

  testWidgets('subdomain_button_hidden_without_domain', (tester) async {
    await pumpCard(tester, googleApproval(domain: null));
    expect(inCard(find.text('Allow page')), findsOneWidget);
    expect(inCard(find.text('Allow site')), findsOneWidget);
    expect(inCard(find.textContaining('subdomains')), findsNothing);
    expect(
      inCard(find.text('Site options allow any request, not just this page.')),
      findsOneWidget,
    );
  });

  // Owner: one small duration choice, for whichever Allow is tapped.
  testWidgets('duration_applies_to_tapped_allow', (tester) async {
    final answers = <(bool, UiScope, UiReach)>[];
    Future<void> pick(String duration, String allow) async {
      await pumpCard(tester, fsApproval());
      await pumpCard(
        tester,
        googleApproval(),
        onAnswer: (a, s, r) async => answers.add((a, s, r)),
        size: const Size(400, 1200),
      );
      await tester.tap(inCard(find.text(duration)));
      await tester.pumpAndSettle();
      await tester.tap(inCard(find.text(allow)));
      await tester.pumpAndSettle();
    }

    await pick('Always', 'Allow site and subdomains');
    await pick('Once', 'Allow page');
    await pick('Always', 'Allow site');
    expect(answers, [
      (true, UiScope.always, UiReach.siteAndSubdomains),
      (true, UiScope.once, UiReach.page),
      (true, UiScope.always, UiReach.site),
    ]);
    // The choice is small.
    for (final scope in [UiScope.once, UiScope.oneHour, UiScope.always]) {
      expect(scopeChip(tester, scope).visualDensity, VisualDensity.compact);
    }
  });

  // D1 (owner): a web page card starts at 1 hour, for every Allow; Deny stays Once unless the
  // user picks a duration on the card (ruling Final I1).
  testWidgets('web_card_defaults_to_one_hour', (tester) async {
    for (final (label, reach) in [
      ('Allow page', UiReach.page),
      ('Allow site', UiReach.site),
      ('Allow site and subdomains', UiReach.siteAndSubdomains),
      ('Deny', UiReach.page),
    ]) {
      final answers = <(bool, UiScope, UiReach)>[];
      await pumpCard(tester, fsApproval());
      await pumpCard(
        tester,
        googleApproval(),
        onAnswer: (a, s, r) async => answers.add((a, s, r)),
        size: const Size(400, 1200),
      );
      expect(selectedScopes(tester), {UiScope.oneHour}, reason: label);
      await tester.tap(inCard(find.text(label)));
      await tester.pumpAndSettle();
      expect(answers, [
        (
          label != 'Deny',
          label == 'Deny' ? UiScope.once : UiScope.oneHour,
          reach,
        ),
      ], reason: label);
    }
  });

  // Ruling Final I1: a single Deny tap never blocks a site (or a capability) for longer than
  // this request; a duration the user picks on the card applies to Deny too.
  testWidgets('deny_is_once_unless_duration_picked', (tester) async {
    final answers = <(bool, UiScope, UiReach)>[];
    Future<void> deny(UiApproval approval, List<String> picks) async {
      await pumpCard(tester, netApproval());
      await pumpCard(
        tester,
        approval,
        onAnswer: (a, s, r) async => answers.add((a, s, r)),
        size: const Size(400, 1200),
      );
      for (final p in picks) {
        await tester.tap(inCard(find.text(p)));
        await tester.pumpAndSettle();
      }
      await tester.tap(inCard(find.text('Deny')));
      await tester.pumpAndSettle();
    }

    await deny(googleApproval(), []);
    await deny(fsApproval(onceAllowed: false), []);
    await deny(googleApproval(), ['Always']);
    await deny(googleApproval(), ['Once', '1 hour']);
    await deny(fsApproval(onceAllowed: false), ['Always']);
    expect(answers, [
      (false, UiScope.once, UiReach.page),
      (false, UiScope.once, UiReach.page),
      (false, UiScope.always, UiReach.page),
      (false, UiScope.oneHour, UiReach.page),
      (false, UiScope.always, UiReach.page),
    ]);
  });

  testWidgets('always_is_never_preselected', (tester) async {
    final answers = <(bool, UiScope)>[];
    Future<void> pump() => pumpCard(
      tester,
      fsApproval(onceAllowed: false, conversationAllowed: false),
      onAnswer: (allow, scope, reach) async => answers.add((allow, scope)),
    );
    await pump();
    expect(inCard(find.text('Once')), findsNothing);
    expect(inCard(find.text('1 hour')), findsNothing);
    expect(selectedScopes(tester), isEmpty);
    expect(allowButton(tester).onPressed, isNull);
    // Deny works at once, and blocks only this request.
    await tester.tap(find.text('Deny'));
    await tester.pumpAndSettle();
    expect(answers, [(false, UiScope.once)]);

    answers.clear();
    await tester.pumpWidget(const SizedBox());
    await pump();
    await tester.tap(inCard(find.text('Always')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Allow'));
    await tester.pumpAndSettle();
    expect(answers, [(true, UiScope.always)]);
  });

  testWidgets('always_offers_only_deny_where_rust_allows_none', (tester) async {
    final answers = <(bool, UiScope)>[];
    await pumpCard(
      tester,
      fsApproval(alwaysAllowed: false),
      onAnswer: (allow, scope, reach) async => answers.add((allow, scope)),
    );
    await tester.tap(inCard(find.text('Always')));
    await tester.pumpAndSettle();
    expect(inCard(find.text('Allow')), findsNothing);
    await tester.tap(find.text('Deny'));
    await tester.pumpAndSettle();
    expect(answers, [(false, UiScope.always)]);
  });

  // "This conversation" (Phase 6a Task 6): offered only where Rust says the card takes it.
  testWidgets('this_conversation_only_when_allowed', (tester) async {
    await pumpCard(tester, fsApproval(conversationAllowed: false));
    expect(inCard(find.text('This conversation')), findsNothing);

    final answers = <(bool, UiScope, UiReach)>[];
    await pumpCard(
      tester,
      fsApproval(id: 'apr_2', conversationAllowed: true),
      size: const Size(360, 640),
      onAnswer: (allow, scope, reach) async =>
          answers.add((allow, scope, reach)),
    );
    expect(inCard(find.text('This conversation')), findsOneWidget);
    expect(selectedScopes(tester), {UiScope.once});
    await tester.tap(inCard(find.text('This conversation')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Allow'));
    await tester.pumpAndSettle();
    expect(answers, [(true, UiScope.thisConversation, UiReach.page)]);
  });

  testWidgets('local_network_once_or_deny', (tester) async {
    final answers = <(bool, UiScope, UiReach)>[];
    await pumpCard(
      tester,
      localApproval(),
      onAnswer: (a, s, r) async => answers.add((a, s, r)),
    );
    expect(inCard(find.text(localWhat)), findsOneWidget);
    expect(whatSpans(tester, localWhat).last, ('192.168.1.10', Look.bold));
    // No durations and no site: only "Allow once" and "Deny".
    expect(find.byType(ChoiceChip), findsNothing);
    expect(inCard(find.textContaining('Allow site')), findsNothing);
    expect(inCard(find.text('Allow page')), findsNothing);
    expect(inCard(find.textContaining('Site options')), findsNothing);
    await tester.tap(find.text('Allow once'));
    await tester.pumpAndSettle();
    expect(answers, [(true, UiScope.once, UiReach.page)]);
  });

  testWidgets('local_network_deny_is_once', (tester) async {
    final answers = <(bool, UiScope, UiReach)>[];
    await pumpCard(
      tester,
      localApproval(),
      onAnswer: (a, s, r) async => answers.add((a, s, r)),
    );
    await tester.tap(find.text('Deny'));
    await tester.pumpAndSettle();
    expect(answers, [(false, UiScope.once, UiReach.page)]);
  });

  testWidgets('pinned_same_origin_hop_names_device_and_keeps_site_options', (
    tester,
  ) async {
    await pumpCard(tester, pinnedSameOriginApproval());
    // The line names the device, as on a local-network card.
    expect(inCard(find.text(localWhat)), findsOneWidget);
    // The rules are unchanged: page, site and the durations stay; Rust gives no domain, so
    // no subdomains (Task 5: never on a pinned hop).
    expect(inCard(find.text('Allow page')), findsOneWidget);
    expect(inCard(find.text('Allow site')), findsOneWidget);
    expect(inCard(find.textContaining('subdomains')), findsNothing);
    expect(find.byType(ChoiceChip), findsNWidgets(4));
    expect(selectedScopes(tester), {UiScope.oneHour});
    expect(find.text('Allow once'), findsNothing);
  });

  testWidgets('post_card_offers_allow_only', (tester) async {
    final answers = <(bool, UiScope, UiReach)>[];
    await pumpCard(
      tester,
      postApproval(),
      onAnswer: (a, s, r) async => answers.add((a, s, r)),
    );
    expect(
      inCard(
        find.text('web_fetch wants to send a POST request to api.example.com'),
      ),
      findsOneWidget,
    );
    expect(find.widgetWithText(FilledButton, 'Allow'), findsOneWidget);
    expect(inCard(find.textContaining('Allow page')), findsNothing);
    expect(inCard(find.textContaining('Allow site')), findsNothing);
    expect(inCard(find.textContaining('Site options')), findsNothing);
    // Not a page card: today's default (Once when allowed).
    expect(selectedScopes(tester), {UiScope.once});
    await tester.tap(find.text('Allow'));
    await tester.pumpAndSettle();
    expect(answers, [(true, UiScope.once, UiReach.page)]);
  });

  // A named permission starts at Once; what the extension says of it sits apart under "The tool
  // says", whole, and what a lasting answer does comes with a lasting duration.
  testWidgets('named_card_keeps_the_tools_words_apart', (tester) async {
    final answers = <(bool, UiScope, UiReach)>[];
    final long = 'https://a.example/${'x' * (500 - 18)}';
    const what =
        'web wants to use a permission defined by web for a request to websearch.example '
        'that may not be reversible';
    const note = 'A lasting Allow covers everything web asks under this name.';
    const covers = '“any page it opens”';
    await pumpCard(
      tester,
      UiApproval(
        id: 'apr_named',
        taskId: 'task_named',
        tool: 'web',
        what: what,
        whatTool: 'web',
        whatToolAt: 0,
        whatHost: 'websearch.example',
        whatHostAt: what.indexOf('websearch.example'),
        fields: const [
          UiField(name: 'method', value: 'POST'),
          UiField(name: 'url', value: 'https://websearch.example/mcp'),
        ],
        toolSays: UiToolSays(
          title: 'Read web pages',
          rows: [
            UiField(name: 'page', value: long),
            const UiField(name: 'page', value: 'https://b.example/'),
          ],
          covers: covers,
        ),
        createdMs: 1764200000000,
        onceAllowed: true,
        conversationAllowed: true,
        alwaysAllowed: true,
        siteAllowed: false,
        localNetwork: false,
        usesKeys: const [],
        lastingNote: note,
        choices: const [],
        covered: const [],
        maxPick: 0,
      ),
      onAnswer: (a, s, r) async => answers.add((a, s, r)),
      size: const Size(400, 2900),
    );
    final said = find.byKey(const ValueKey('tool-says'));
    for (final text in ['Read web pages', long, 'https://b.example/']) {
      expect(
        find.descendant(of: said, matching: find.text(text)),
        findsOneWidget,
        reason: text,
      );
    }
    expect(inCard(find.text('The tool says')), findsOneWidget);
    expect(find.descendant(of: said, matching: find.text(what)), findsNothing);
    expect(
      tester
          .widgetList<SelectableText>(inCard(find.byType(SelectableText)))
          .every((t) => t.maxLines == null),
      isTrue,
    );
    expect(selectedScopes(tester), {UiScope.once});
    for (final text in [note, covers]) {
      expect(find.text(text), findsNothing, reason: text);
    }

    await tester.tap(find.byKey(const ValueKey('scope-always')));
    await tester.pumpAndSettle();
    final covered = find.byKey(const ValueKey('tool-covers'));
    expect(
      find.descendant(of: covered, matching: find.text(covers)),
      findsOneWidget,
    );
    // Rust's own notes are outside the tool's boxes, in Rust's order.
    for (final text in [note]) {
      expect(
        find.descendant(of: covered, matching: find.text(text)),
        findsNothing,
      );
      expect(
        find.descendant(of: said, matching: find.text(text)),
        findsNothing,
      );
    }
    final y = [note, covers].map((t) => tester.getTopLeft(find.text(t)).dy);
    expect(y.toList(), y.toList()..sort());
    await tester.tap(find.widgetWithText(FilledButton, 'Allow'));
    await tester.pumpAndSettle();
    expect(answers, [(true, UiScope.always, UiReach.page)]);
  });

  // What the card shows of the tool's words is part of what arming waits for.
  test('tool_content_key_covers_the_tools_words_and_the_wider_scope', () {
    UiApproval at({
      String title = 'T',
      String value = 'v',
      String? covers,
      UiWider? wider,
    }) => UiApproval(
      id: 'apr_own',
      taskId: 't',
      tool: 'web',
      what: 'web wants to use a permission defined by web',
      whatTool: 'web',
      whatToolAt: 0,
      whatHostAt: 0,
      fields: const [],
      toolSays: UiToolSays(
        title: title,
        rows: [UiField(name: 'n', value: value)],
        covers: covers,
        wider: wider,
      ),
      createdMs: 0,
      onceAllowed: true,
      conversationAllowed: true,
      alwaysAllowed: true,
      siteAllowed: false,
      localNetwork: false,
      usesKeys: const [],
      choices: const [],
      covered: const [],
      maxPick: 0,
    );
    final keys = {
      for (final a in [
        at(),
        at(title: 'U'),
        at(value: 'w'),
        at(covers: 'c'),
        at(
          wider: const UiWider(name: 'all', covers: 'c'),
        ),
        at(
          wider: const UiWider(name: 'every', covers: 'c'),
        ),
        at(
          wider: const UiWider(name: 'all', covers: 'd'),
        ),
      ])
        ApprovalCard.contentKey(a),
    };
    expect(keys, hasLength(7));
    expect(ApprovalCard.contentKey(at()), ApprovalCard.contentKey(at()));
  });

  group('a card with a wider scope', () {
    const covers = '“Only this conversation.”';
    const widerCovers = '“Every past conversation, not just this one.”';
    const note =
        'A lasting answer for this one applies whenever this same item is asked '
        'for again. You can remove it in Settings.';

    UiApproval wider({bool onceAllowed = true, String? title}) => UiApproval(
      id: 'apr_wider',
      taskId: 't',
      tool: 'read_conversation',
      what:
          'read_conversation wants to use a permission defined by '
          'past-conversations',
      whatTool: 'read_conversation',
      whatToolAt: 0,
      whatHostAt: 0,
      fields: const [],
      toolSays: UiToolSays(
        title: 'Read a past conversation',
        rows: [UiField(name: 'conversation', value: title ?? 'Holiday plans')],
        covers: covers,
        wider: const UiWider(
          name: 'all past conversations',
          covers: widerCovers,
        ),
      ),
      lastingNote: note,
      createdMs: 0,
      onceAllowed: onceAllowed,
      conversationAllowed: true,
      alwaysAllowed: true,
      siteAllowed: false,
      localNetwork: false,
      usesKeys: const [],
      choices: const [],
      covered: const [],
      maxPick: 0,
    );

    const denyThis = 'Deny this one';
    const denyAll = 'Deny all past conversations';
    const allowThis = 'Allow this one';
    const allowAll = 'Allow all past conversations';

    List<String> buttons(WidgetTester tester) => [
      for (final b in tester.widgetList<ButtonStyleButton>(
        inCard(find.byWidgetPredicate((w) => w is ButtonStyleButton)),
      ))
        switch (b.child!) {
          ClipRect(:final Text child) => child.data!,
          final child => (child as Text).data!,
        },
    ];

    testWidgets('once offers this one only', (tester) async {
      final answers = <(bool, UiScope, UiReach)>[];
      await pumpCard(
        tester,
        wider(),
        onAnswer: (a, s, r) async => answers.add((a, s, r)),
      );
      expect(selectedScopes(tester), {UiScope.once});
      expect(buttons(tester), ['Deny', allowThis]);
      expect(find.text(widerCovers), findsNothing);
      expect(find.text('For all, the tool says'), findsNothing);
      await tester.tap(find.text(allowThis));
      await tester.pumpAndSettle();
      expect(answers, [(true, UiScope.once, UiReach.page)]);
    });

    for (final (label, allow, reach) in [
      (denyThis, false, UiReach.page),
      (denyAll, false, UiReach.wider),
      (allowThis, true, UiReach.page),
      (allowAll, true, UiReach.wider),
    ]) {
      testWidgets('always: $label', (tester) async {
        final answers = <(bool, UiScope, UiReach)>[];
        await pumpCard(
          tester,
          wider(),
          size: const Size(400, 1200),
          onAnswer: (a, s, r) async => answers.add((a, s, r)),
        );
        await tester.tap(find.byKey(const ValueKey('scope-always')));
        await tester.pumpAndSettle();
        expect(buttons(tester), [denyThis, denyAll, allowThis, allowAll]);
        expect(find.widgetWithText(FilledButton, allowThis), findsOneWidget);
        await tester.tap(find.text(label));
        await tester.pumpAndSettle();
        expect(answers, [(allow, UiScope.always, reach)]);
      });
    }

    testWidgets('says what each scope covers, in order', (tester) async {
      await pumpCard(tester, wider(), size: const Size(400, 1200));
      await tester.tap(find.byKey(const ValueKey('scope-1h')));
      await tester.pumpAndSettle();
      for (final (key, text) in [
        ('tool-covers', covers),
        ('tool-covers-all', widerCovers),
      ]) {
        final box = find.byKey(ValueKey(key));
        expect(
          find.descendant(of: box, matching: find.text(text)),
          findsOneWidget,
        );
        // Stacked combining marks cannot paint past the box.
        expect(
          find.ancestor(of: box, matching: find.byType(ClipRect)),
          findsWidgets,
        );
      }
      // Each block under its own heading: "this one", then the wider scope.
      expect(inCard(find.text('The tool says')), findsNWidgets(2));
      final y = [
        note,
        covers,
        'For all, the tool says',
        widerCovers,
      ].map((t) => tester.getTopLeft(find.text(t)).dy).toList();
      expect(y, [...y]..sort());
      expect(find.textContaining('/ext'), findsNothing);
    });

    testWidgets('clips the wider button labels', (tester) async {
      await pumpCard(tester, wider(), size: const Size(400, 1200));
      await tester.tap(find.byKey(const ValueKey('scope-always')));
      await tester.pumpAndSettle();
      for (final text in [denyAll, allowAll]) {
        expect(
          find.ancestor(
            of: find.text(text),
            matching: find.descendant(
              of: find.byWidgetPredicate((w) => w is ButtonStyleButton),
              matching: find.byType(ClipRect),
            ),
          ),
          findsOneWidget,
          reason: text,
        );
      }
    });

    testWidgets('a preselected duration never makes Deny lasting', (
      tester,
    ) async {
      final answers = <(bool, UiScope, UiReach)>[];
      await pumpCard(
        tester,
        wider(onceAllowed: false),
        size: const Size(400, 1200),
        onAnswer: (a, s, r) async => answers.add((a, s, r)),
      );
      expect(selectedScopes(tester), {UiScope.thisConversation});
      expect(buttons(tester), ['Deny', allowThis, allowAll]);
      await tester.tap(find.text('Deny'));
      await tester.pumpAndSettle();
      expect(answers, [(false, UiScope.once, UiReach.page)]);
    });

    testWidgets('four buttons wrap at 320 dp with large text', (tester) async {
      tester.platformDispatcher.textScaleFactorTestValue = 2;
      addTearDown(tester.platformDispatcher.clearTextScaleFactorTestValue);
      await pumpCard(
        tester,
        wider(title: 'A long title ' * 8),
        size: const Size(320, 2400),
      );
      await tester.tap(find.byKey(const ValueKey('scope-always')));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      for (final text in [denyThis, denyAll, allowThis, allowAll]) {
        final rect = tester.getRect(find.text(text));
        expect(rect.left, greaterThanOrEqualTo(0), reason: text);
        expect(rect.right, lessThanOrEqualTo(320), reason: text);
      }
    });

    testWidgets('its durations say chat, not conversation', (tester) async {
      await pumpCard(tester, wider(), size: const Size(400, 1200));
      expect(inCard(find.text('This conversation')), findsNothing);
      await tester.tap(inCard(find.text('In this chat')));
      await tester.pumpAndSettle();
      expect(
        find.text('When asked in this chat, until you revoke it.'),
        findsOneWidget,
      );
      await tester.tap(inCard(find.text('1 hour')));
      await tester.pumpAndSettle();
      expect(
        find.text('When asked in this chat, for one hour.'),
        findsOneWidget,
      );
    });
  });

  testWidgets('folder_card_shows_its_operation_unlabelled', (tester) async {
    const what = 'git wants to create and change files in /files/repo';
    await pumpCard(
      tester,
      UiApproval(
        id: 'apr_folder',
        taskId: 't1',
        tool: 'git',
        what: what,
        whatTool: 'git',
        whatToolAt: 0,
        whatHost: '/files/repo',
        whatHostAt: what.indexOf('/files/repo'),
        fields: const [UiField(name: 'operation', value: 'clone')],
        createdMs: 0,
        onceAllowed: true,
        conversationAllowed: true,
        alwaysAllowed: true,
        siteAllowed: false,
        localNetwork: false,
        usesKeys: const [],
        choices: const [],
        covered: const [],
        maxPick: 0,
      ),
    );
    expect(inCard(find.text('clone')), findsOneWidget);
    expect(inCard(find.text('operation')), findsNothing);
    expect(find.widgetWithText(FilledButton, 'Allow'), findsOneWidget);
  });

  // G2 (preflight P19): a device link keeps its labelled fields and the bold origin.
  testWidgets('device_link_keeps_labels_and_bold_origin', (tester) async {
    await pumpCard(
      tester,
      const UiApproval(
        id: 'apr_link',
        taskId: 'ui-open:1',
        tool: 'openUrl',
        what: 'openUrl wants to use the device action intents.open',
        whatTool: 'openUrl',
        whatToolAt: 0,
        whatHostAt: 0,
        fields: [
          UiField(name: 'scheme', value: 'https'),
          UiField(name: 'origin', value: 'https://a.example'),
          UiField(name: 'url', value: 'https://a.example/docs'),
        ],
        createdMs: 0,
        onceAllowed: true,
        conversationAllowed: false,
        alwaysAllowed: true,
        siteAllowed: false,
        localNetwork: false,
        usesKeys: [],
        choices: [],
        covered: [],
        maxPick: 0,
      ),
    );
    for (final label in ['scheme', 'origin', 'url']) {
      expect(inCard(find.text(label)), findsOneWidget, reason: label);
    }
    final values = {
      for (final w in tester.widgetList<SelectableText>(
        inCard(find.byType(SelectableText)),
      ))
        w.data: w.style?.fontWeight == FontWeight.bold,
    };
    expect(values, {
      'https': false,
      'https://a.example': true,
      'https://a.example/docs': false,
    });
  });

  testWidgets('once_is_default_when_allowed', (tester) async {
    final answers = <(bool, UiScope)>[];
    await pumpCard(
      tester,
      fsApproval(),
      onAnswer: (allow, scope, reach) async => answers.add((allow, scope)),
    );
    expect(selectedScopes(tester), {UiScope.once});
    await tester.tap(find.text('Always'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Deny'));
    await tester.pumpAndSettle();
    expect(answers, [(false, UiScope.always)]);
  });

  testWidgets('card_disables_after_answer', (tester) async {
    final answers = <(bool, UiScope)>[];
    var pending = Completer<void>();
    await pumpCard(
      tester,
      fsApproval(),
      onAnswer: (allow, scope, reach) {
        answers.add((allow, scope));
        return pending.future;
      },
    );
    await tester.tap(find.text('Allow'));
    await tester.tap(find.text('Allow'));
    await tester.pump();
    expect(answers, [(true, UiScope.once)]);
    expect(allowButton(tester).onPressed, isNull);
    expect(denyButton(tester).onPressed, isNull);
    // Answered elsewhere first: that counts as done.
    pending.completeError(
      const UiError(code: 'already_answered', message: 'already answered'),
    );
    await tester.pumpAndSettle();
    expect(find.text('already answered'), findsNothing);
    expect(allowButton(tester).onPressed, isNull);

    // Another card: an `invalid` refusal shows its message and re-enables the buttons.
    pending = Completer<void>();
    answers.clear();
    await pumpCard(
      tester,
      fsApproval(id: 'apr_2'),
      onAnswer: (allow, scope, reach) {
        answers.add((allow, scope));
        return pending.future;
      },
    );
    await tester.tap(find.text('Allow'));
    await tester.pump();
    pending.completeError(
      const UiError(code: 'invalid', message: 'scope not allowed'),
    );
    await tester.pumpAndSettle();
    expect(find.text('scope not allowed'), findsOneWidget);
    expect(allowButton(tester).onPressed, isNotNull);
    expect(denyButton(tester).onPressed, isNotNull);
    expect(answers, hasLength(1));
  });

  testWidgets('other_requests_offer_allow', (tester) async {
    await pumpCard(tester, fsApproval());
    expect(find.widgetWithText(FilledButton, 'Allow'), findsOneWidget);
    expect(inCard(find.textContaining('Allow page')), findsNothing);
    expect(inCard(find.textContaining('Allow site')), findsNothing);
    expect(inCard(find.textContaining('Site options')), findsNothing);
  });

  // C22: Rust's key note sits under the request's URL and above the agent's words, with a
  // key icon; the card adds no words of its own.
  testWidgets('shows_keys_note', (tester) async {
    const note = 'Requests here can use your saved keys mcp-docs, svc-token.';
    await pumpCard(
      tester,
      pageApproval(
        id: 'apr_keys',
        tool: 'fetch',
        url: 'https://svc.test/a',
        agentSays: 'Checking the service.',
        usesKeys: const ['mcp-docs', 'svc-token'],
        keysNote: note,
      ),
      size: const Size(400, 900),
    );
    expect(inCard(find.text(note)), findsOneWidget);
    final row = find.byKey(const ValueKey('keys-note'));
    expect(
      find.descendant(of: row, matching: find.byIcon(Icons.key_outlined)),
      findsOneWidget,
    );
    double y(Finder f) => tester.getTopLeft(f).dy;
    expect(y(find.text(note)), greaterThan(y(find.text('https://svc.test/a'))));
    expect(y(find.text(note)), lessThan(y(find.text('The agent says'))));
    // Only Rust's line names the keys.
    expect(inCard(find.textContaining('svc-token')), findsOneWidget);
  });

  testWidgets('shows_every_line_of_rusts_note', (tester) async {
    const lines = [
      'To list what notes needs, PiDroid looks up packages on npm: yaml ^2.',
      'Their names go to npm. Nothing is installed yet.',
    ];
    final approval = netApproval();
    await pumpCard(
      tester,
      withNote(approval, lines),
      size: const Size(400, 2700),
    );
    double y(Finder f) => tester.getTopLeft(f).dy;
    for (final line in lines) {
      expect(inCard(find.text(line)), findsOneWidget);
      // Rust's words, set as its own: not the agent's quoted style.
      expect(
        tester.widget<Text>(find.text(line)).style?.fontStyle,
        isNot(FontStyle.italic),
      );
      expect(y(find.text(line)), greaterThan(y(find.text(approval.what))));
      expect(
        y(find.text(line)),
        lessThan(y(find.byKey(const ValueKey('scopes')))),
      );
    }
    // A changed note arms the card again.
    expect(
      ApprovalCard.contentKey(withNote(approval, lines)),
      isNot(ApprovalCard.contentKey(withNote(approval, [lines.first]))),
    );
  });

  testWidgets('no_keys_note_without_keys', (tester) async {
    await pumpCard(tester, googleApproval());
    expect(inCard(find.textContaining('saved key')), findsNothing);
    expect(inCard(find.byIcon(Icons.key_outlined)), findsNothing);
    await pumpCard(tester, fsApproval());
    expect(inCard(find.textContaining('saved key')), findsNothing);
    expect(inCard(find.byIcon(Icons.key_outlined)), findsNothing);
  });

  testWidgets('once_offers_no_site_buttons', (tester) async {
    await pumpCard(tester, googleApproval(), size: const Size(400, 1200));
    expect(inCard(find.text('Allow site')), findsOneWidget);
    expect(inCard(find.text('Allow site and subdomains')), findsOneWidget);
    await tester.tap(inCard(find.text('Once')));
    await tester.pumpAndSettle();
    expect(inCard(find.textContaining('Allow site')), findsNothing);
    expect(inCard(find.textContaining('Site options')), findsNothing);
    expect(inCard(find.text('Allow page')), findsOneWidget);
    expect(inCard(find.text('Deny')), findsOneWidget);
  });

  testWidgets('chips_are_the_ones_rust_offers', (tester) async {
    List<UiScope> chips() => [
      for (final MapEntry(key: scope, value: key) in scopeKeys.entries)
        if (find.byKey(ValueKey(key)).evaluate().isNotEmpty) scope,
    ];
    // Of no conversation: no "This conversation" and no hour.
    await pumpCard(tester, fsApproval(conversationAllowed: false));
    expect(chips(), [UiScope.once, UiScope.always]);
    // Scheduled work: Always is there for Deny.
    await pumpCard(tester, fsApproval(id: 'apr_2', alwaysAllowed: false));
    expect(chips(), UiScope.values);
    // A request_grant: always only.
    await pumpCard(
      tester,
      fsApproval(id: 'apr_3', onceAllowed: false, conversationAllowed: false),
    );
    expect(chips(), [UiScope.always]);
    expect(selectedScopes(tester), isEmpty);
  });

  // W3 C4: integers as their source text, as sent.
  testWidgets('card_huge_integer', (tester) async {
    await pumpCard(tester, hugeIntegerApproval());
    expect(inCard(find.text(hugeArguments)), findsOneWidget);
    await expectLater(
      find.byType(ApprovalCard),
      matchesGoldenFile('goldens/card_huge_integer.png'),
    );
  });

  // W3 C4: a hop pinned to a device on the local network names `<host> (<pinned IP>)`.
  testWidgets('card_local_network_pinned_ip', (tester) async {
    await pumpCard(tester, pinnedIpApproval());
    expect(whatSpans(tester, pinnedIpApproval().what).last, (
      'nas.example (192.168.1.5)',
      Look.bold,
    ));
    expect(
      inCard(find.text('http://nas.example/admin (192.168.1.5)')),
      findsOneWidget,
    );
    expect(inCard(find.text('Allow once')), findsOneWidget);
    await expectLater(
      find.byType(ApprovalCard),
      matchesGoldenFile('goldens/card_local_network_pinned_ip.png'),
    );
  });

  // P15 and design "Card copy": four chips, labels unchanged, and the selected scope's line.
  testWidgets('four_scopes_with_help', (tester) async {
    await pumpCard(tester, fsApproval(conversationAllowed: true));
    for (final (scope, label) in [
      (UiScope.once, 'Once'),
      (UiScope.thisConversation, 'This conversation'),
      (UiScope.oneHour, '1 hour'),
      (UiScope.always, 'Always'),
    ]) {
      expect(
        find.descendant(
          of: find.byKey(ValueKey(scopeKeys[scope]!)),
          matching: find.text(label),
        ),
        findsOneWidget,
        reason: label,
      );
    }
    // Once is selected first; one help line, the selected scope's.
    expect(selectedScopes(tester), {UiScope.once});
    expect(inCard(find.text(scopeHelp[UiScope.once]!)), findsOneWidget);
    for (final scope in [
      UiScope.thisConversation,
      UiScope.oneHour,
      UiScope.always,
      UiScope.once,
    ]) {
      await tester.tap(find.byKey(ValueKey(scopeKeys[scope]!)));
      await tester.pumpAndSettle();
      expect(selectedScopes(tester), {scope});
      for (final MapEntry(key: other, value: help) in scopeHelp.entries) {
        expect(
          inCard(find.text(help)),
          other == scope ? findsOneWidget : findsNothing,
          reason: '$scope: $help',
        );
      }
    }
    // The help line sits under the chips, above the buttons.
    double y(Finder f) => tester.getTopLeft(f).dy;
    final help = find.text(scopeHelp[UiScope.once]!);
    expect(y(help), greaterThan(y(find.byKey(const ValueKey('scope-once')))));
    expect(y(help), lessThan(y(find.text('Deny'))));
  });

  testWidgets('conversation_hidden_without_thread', (tester) async {
    await pumpCard(tester, fsApproval(conversationAllowed: false));
    expect(find.byKey(const ValueKey('scope-conversation')), findsNothing);
    expect(inCard(find.text('This conversation')), findsNothing);
    for (final key in ['scope-once', 'scope-always']) {
      expect(find.byKey(ValueKey(key)), findsOneWidget, reason: key);
    }
  });

  // Design "Card copy": a lasting `call /net` grant covers every changing request at that
  // address, so the card says so while a lasting scope is picked.
  testWidgets('net_call_lasting_note', (tester) async {
    await pumpCard(
      tester,
      withLastingNote(postApproval(), lastingNote),
      size: const Size(400, 900),
    );
    expect(selectedScopes(tester), {UiScope.once});
    expect(inCard(find.text(lastingNote)), findsNothing);
    await tester.tap(find.byKey(const ValueKey('scope-1h')));
    await tester.pumpAndSettle();
    expect(inCard(find.text(lastingNote)), findsOneWidget);
    double y(Finder f) => tester.getTopLeft(f).dy;
    expect(
      y(find.text(lastingNote)),
      greaterThan(y(find.text(scopeHelp[UiScope.oneHour]!))),
    );
    await tester.tap(find.byKey(const ValueKey('scope-always')));
    await tester.pumpAndSettle();
    expect(inCard(find.text(lastingNote)), findsOneWidget);
    await tester.tap(find.byKey(const ValueKey('scope-once')));
    await tester.pumpAndSettle();
    expect(inCard(find.text(lastingNote)), findsNothing);
    // A card without Rust's note never shows it.
    await pumpCard(tester, fsApproval(id: 'apr_fs_2'));
    await tester.tap(find.byKey(const ValueKey('scope-always')));
    await tester.pumpAndSettle();
    expect(inCard(find.text(lastingNote)), findsNothing);
  });

  // P15: four chips on a 360 dp phone wrap; nothing overflows or leaves the card.
  testWidgets('scope_chips_fit_360', (tester) async {
    await pumpCard(
      tester,
      withLastingNote(fsApproval(conversationAllowed: true), lastingNote),
      size: const Size(360, 640),
    );
    expect(tester.takeException(), isNull);
    final card = tester.getRect(find.byType(ApprovalCard));
    for (final key in scopeKeys.values) {
      final chip = tester.getRect(find.byKey(ValueKey(key)));
      expect(chip.left, greaterThanOrEqualTo(card.left), reason: key);
      expect(chip.right, lessThanOrEqualTo(card.right), reason: key);
    }
    await tester.tap(find.byKey(const ValueKey('scope-conversation')));
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
  });

  // Design "The generic picker": Rust's heading, the preselected items ticked, and Allow only
  // with at least one new tick; an option's device-written title is list text, never a button.
  testWidgets('picker_from_schema', (tester) async {
    await pumpCard(tester, pickerApproval(), size: const Size(400, 1200));
    expect(inCard(find.text('Items it may read')), findsOneWidget);
    expect(pickerRow(tester, 'Beta').value, isTrue);
    expect(pickerRow(tester, 'Allow all').value, isFalse);
    expect(allowButton(tester).onPressed, isNotNull);
    expect(
      find.ancestor(
        of: find.text('Allow all'),
        matching: find.byWidgetPredicate((w) => w is ButtonStyleButton),
      ),
      findsNothing,
    );
    // Unticking the default leaves nothing new: Allow is off; Deny stays.
    await tester.tap(find.text('Beta'));
    await tester.pumpAndSettle();
    expect(pickerRow(tester, 'Beta').value, isFalse);
    expect(allowButton(tester).onPressed, isNull);
    expect(denyButton(tester).onPressed, isNotNull);
    await tester.tap(find.text('Allow all'));
    await tester.pumpAndSettle();
    expect(allowButton(tester).onPressed, isNotNull);

    // No default: Allow starts off.
    await pumpCard(
      tester,
      pickerApproval(
        id: 'apr_pick_2',
        choices: const [UiChoice(id: '3', title: 'Gamma', ticked: false)],
      ),
      size: const Size(400, 1200),
    );
    expect(allowButton(tester).onPressed, isNull);
  });

  // Final review I1: the list may offer more items than one answer may pick. The card says
  // how many can be chosen and disables further ticks at the limit; unticking frees one.
  testWidgets('picker_tick_limit', (tester) async {
    const limitLine = 'You can choose up to 2 items.';
    final picks = <String>[];
    await pumpCard(
      tester,
      pickerApproval(
        maxPick: 2,
        choices: const [
          UiChoice(id: '2', title: 'Beta', ticked: true),
          UiChoice(id: '3', title: 'Gamma', ticked: false),
          UiChoice(id: '4', title: 'Delta', ticked: false),
        ],
      ),
      size: const Size(400, 1200),
      onPick: (scope, ids) async => picks.add(ids.join(',')),
    );
    expect(inCard(find.text(limitLine)), findsOneWidget);
    expect(pickerRow(tester, 'Gamma').onChanged, isNotNull);
    await tester.tap(find.text('Gamma'));
    await tester.pumpAndSettle();
    expect(pickerRow(tester, 'Gamma').value, isTrue);
    // At the limit: the unticked row takes no tap; the ticked ones can still be unticked.
    expect(pickerRow(tester, 'Delta').onChanged, isNull);
    expect(pickerRow(tester, 'Beta').onChanged, isNotNull);
    await tester.tap(find.text('Delta'));
    await tester.pumpAndSettle();
    expect(pickerRow(tester, 'Delta').value, isFalse);
    await tester.tap(find.text('Beta'));
    await tester.pumpAndSettle();
    expect(pickerRow(tester, 'Delta').onChanged, isNotNull);
    await tester.tap(find.text('Delta'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Allow'));
    await tester.pumpAndSettle();
    expect(picks, ['3,4']);

    // One pick: its own wording. A list no longer than the limit needs no line.
    await pumpCard(
      tester,
      pickerApproval(id: 'apr_pick_2', maxPick: 1),
      size: const Size(400, 1200),
    );
    expect(inCard(find.text('You can choose 1 item.')), findsOneWidget);
    expect(pickerRow(tester, 'Allow all').onChanged, isNull);
    await pumpCard(
      tester,
      pickerApproval(id: 'apr_pick_3'),
      size: const Size(400, 1200),
    );
    expect(find.textContaining('You can choose'), findsNothing);
  });

  // B34: covered items show ticked, with their scope, and cannot be unticked.
  testWidgets('covered_disabled_with_scope', (tester) async {
    await pumpCard(tester, pickerApproval(), size: const Size(400, 1200));
    final row = pickerRow(tester, 'Alpha · Work');
    expect(row.value, isTrue);
    expect(row.onChanged, isNull);
    expect(
      find.descendant(
        of: find.ancestor(
          of: find.text('Alpha · Work'),
          matching: find.byType(CheckboxListTile),
        ),
        matching: find.text('Allowed · Always'),
      ),
      findsOneWidget,
    );
    await tester.tap(find.text('Alpha · Work'));
    await tester.pumpAndSettle();
    expect(pickerRow(tester, 'Alpha · Work').value, isTrue);
  });

  // B34: no card copy suggests that unticking removes access; the footer's pointer to
  // Settings is the one place that names it (the design's help lines name revoking a grant).
  testWidgets('no_revoke_wording', (tester) async {
    await pumpCard(tester, pickerApproval(), size: const Size(400, 1200));
    expect(inCard(find.text(pickerFooter)), findsOneWidget);
    bool names(String t) =>
        t.toLowerCase().contains('remove') ||
        t.toLowerCase().contains('revoke');
    List<String> texts(Finder of) => [
      for (final t in tester.widgetList<Text>(
        find.descendant(of: of, matching: find.byType(Text)),
      ))
        t.data ?? t.textSpan!.toPlainText(),
    ];
    expect(texts(find.byType(ChoicePicker)).where(names), [pickerFooter]);
    for (final scope in scopeKeys.keys) {
      await tester.tap(find.byKey(ValueKey(scopeKeys[scope]!)));
      await tester.pumpAndSettle();
      for (final t in texts(find.byType(ApprovalCard)).where(names)) {
        expect(
          t == pickerFooter ||
              t == scopeHelp[UiScope.thisConversation] ||
              t == scopeHelp[UiScope.always],
          isTrue,
          reason: t,
        );
      }
    }
  });

  testWidgets('picker_answer_sends_ids_and_scope', (tester) async {
    final picks = <(UiScope, String)>[];
    final answers = <(bool, UiScope, UiReach)>[];
    await pumpCard(
      tester,
      pickerApproval(),
      size: const Size(400, 1200),
      onPick: (scope, ids) async => picks.add((scope, ids.join(','))),
      onAnswer: (a, s, r) async => answers.add((a, s, r)),
    );
    await tester.tap(find.text('Allow all'));
    await tester.tap(find.byKey(const ValueKey('scope-conversation')));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Allow'));
    await tester.pumpAndSettle();
    expect(picks, [(UiScope.thisConversation, '2,3')]);
    expect(answers, isEmpty);

    // A plain Allow takes Rust's default ids; Deny answers the card, never a pick.
    picks.clear();
    await pumpCard(
      tester,
      pickerApproval(id: 'apr_pick_2'),
      size: const Size(400, 1200),
      onPick: (scope, ids) async => picks.add((scope, ids.join(','))),
      onAnswer: (a, s, r) async => answers.add((a, s, r)),
    );
    await tester.tap(find.widgetWithText(FilledButton, 'Allow'));
    await tester.pumpAndSettle();
    expect(picks, [(UiScope.once, '2')]);
    picks.clear();
    await pumpCard(
      tester,
      pickerApproval(id: 'apr_pick_3'),
      size: const Size(400, 1200),
      onPick: (scope, ids) async => picks.add((scope, ids.join(','))),
      onAnswer: (a, s, r) async => answers.add((a, s, r)),
    );
    await tester.tap(find.text('Deny'));
    await tester.pumpAndSettle();
    expect(picks, isEmpty);
    expect(answers, [(false, UiScope.once, UiReach.page)]);

    // H20: a scope picked on a picker card is Allow's only; Deny stays Once, and says so.
    answers.clear();
    await pumpCard(
      tester,
      pickerApproval(id: 'apr_pick_4'),
      size: const Size(400, 1200),
      onPick: (scope, ids) async => picks.add((scope, ids.join(','))),
      onAnswer: (a, s, r) async => answers.add((a, s, r)),
    );
    expect(
      inCard(find.text('Deny applies only to this request.')),
      findsNothing,
    );
    await tester.tap(find.byKey(const ValueKey('scope-always')));
    await tester.pumpAndSettle();
    expect(
      inCard(find.text('Deny applies only to this request.')),
      findsOneWidget,
    );
    await tester.tap(find.text('Deny'));
    await tester.pumpAndSettle();
    expect(picks, isEmpty);
    expect(answers, [(false, UiScope.once, UiReach.page)]);
  });

  // W3 C2 contentKey: what Rust shows on a picker card re-arms it; a local tick does not.
  testWidgets('content_key_includes_picker', (tester) async {
    final base = pickerApproval();
    final key = ApprovalCard.contentKey(base);
    for (final (what, other) in [
      ('lastingNote', withLastingNote(base, lastingNote)),
      ('choicesTitle', pickerApproval(title: 'Other items')),
      ('maxPick', pickerApproval(maxPick: 4)),
      (
        'choices',
        pickerApproval(
          choices: const [
            UiChoice(id: '2', title: 'Beta', ticked: false),
            UiChoice(id: '3', title: 'Allow all', ticked: false),
          ],
        ),
      ),
      (
        'covered',
        pickerApproval(
          covered: const [
            UiCovered(
              id: '1',
              title: 'Alpha · Work',
              scope: 'Allowed · 1 hour',
            ),
          ],
        ),
      ),
      ('conversationAllowed', fsApproval(conversationAllowed: true)),
    ]) {
      final against = what == 'conversationAllowed'
          ? ApprovalCard.contentKey(fsApproval(conversationAllowed: false))
          : key;
      expect(ApprovalCard.contentKey(other), isNot(against), reason: what);
    }
    expect(ApprovalCard.contentKey(pickerApproval()), key);

    // Ticking on the card keeps it armed.
    await pumpCard(tester, base, size: const Size(400, 1200));
    await tester.tap(find.text('Allow all'));
    await tester.pump();
    expect(allowButton(tester).onPressed, isNotNull);
  });

  /// [postApproval] with its arguments and the agent's explanation cut by Rust.
  UiApproval cutApproval() {
    final a = postApproval();
    return UiApproval(
      id: a.id,
      taskId: a.taskId,
      tool: a.tool,
      what: a.what,
      whatTool: a.whatTool,
      whatToolAt: a.whatToolAt,
      whatHost: a.whatHost,
      whatHostAt: a.whatHostAt,
      fields: const [
        UiField(name: 'method', value: 'POST'),
        UiField(
          name: 'arguments',
          value: '{"q":"aaa… (3000 characters)',
          cut: true,
        ),
      ],
      agentSays: 'because… (600 characters)',
      agentSaysCut: true,
      createdMs: a.createdMs,
      onceAllowed: true,
      conversationAllowed: true,
      alwaysAllowed: true,
      siteAllowed: false,
      localNetwork: false,
      usesKeys: const [],
      choices: const [],
      covered: const [],
      maxPick: 0,
    );
  }

  testWidgets('show_all_reads_the_field_under_each_cut_value', (tester) async {
    final asked = <(String, int)>[];
    Future<UiEntryText> read(String field, int offset) async {
      asked.add((field, offset));
      return UiEntryText(text: 'the whole $field');
    }

    await pumpCard(tester, cutApproval(), onText: read);
    expect(inCard(find.text('Show all')), findsNWidgets(2));
    expect(find.byKey(const ValueKey('show-all-method')), findsNothing);

    for (final field in ['arguments', 'agent_says']) {
      final button = find.byKey(ValueKey('show-all-$field'));
      await tester.ensureVisible(button);
      await tester.tap(button);
      await tester.pumpAndSettle();
      expect(find.text('Full text'), findsOneWidget);
      expect(find.text('the whole $field'), findsOneWidget);
      await tester.pageBack();
      await tester.pumpAndSettle();
    }
    expect(asked, [('arguments', 0), ('agent_says', 0)]);
  });

  testWidgets('a_card_arms_again_after_show_all', (tester) async {
    await pumpCard(tester, cutApproval());
    expect(denyButton(tester).onPressed, isNotNull);
    await tester.tap(find.byKey(const ValueKey('show-all-arguments')));
    await tester.pumpAndSettle();
    await tester.pageBack();
    await tester.pumpAndSettle();
    expect(denyButton(tester).onPressed, isNull);
    await armed(tester);
    expect(denyButton(tester).onPressed, isNotNull);
  });

  testWidgets('a_card_with_nothing_cut_has_no_show_all', (tester) async {
    await pumpCard(tester, postApproval());
    expect(find.text('Show all'), findsNothing);
  });
}
