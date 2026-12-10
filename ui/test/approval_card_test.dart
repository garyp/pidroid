import 'dart:async';

// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/approval_card.dart';
import 'package:pidroid/trusted/arming.dart';
import 'package:pidroid/trusted/trusted_frame.dart';

import 'chat_fixtures.dart';
import 'fake_host.dart';

typedef Answer = Future<void> Function(
  bool allow,
  UiScope scope,
  UiReach reach,
);

Future<void> pumpCard(
  WidgetTester tester,
  UiApproval approval, {
  Answer? onAnswer,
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

/// The card's duration choice.
SegmentedButton<UiScope> durations(WidgetTester tester) => tester
    .widget<SegmentedButton<UiScope>>(find.byType(SegmentedButton<UiScope>));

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
      siteAllowed: true,
      localNetwork: false,
      domain: good.domain,
      usesKeys: good.usesKeys,
      choicesTitle: good.choicesTitle,
      choices: good.choices,
      covered: good.covered,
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
    expect(durations(tester).style?.visualDensity, VisualDensity.compact);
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
      expect(durations(tester).selected, {UiScope.oneHour}, reason: label);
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

  testWidgets('once_hidden_when_not_allowed', (tester) async {
    UiScope? answered;
    await pumpCard(
      tester,
      fsApproval(onceAllowed: false),
      onAnswer: (allow, scope, reach) async => answered = scope,
    );
    expect(inCard(find.text('Once')), findsNothing);
    expect(inCard(find.text('1 hour')), findsOneWidget);
    expect(inCard(find.text('Always')), findsOneWidget);
    expect(durations(tester).selected, {UiScope.oneHour});
    await tester.tap(find.text('Allow'));
    await tester.pumpAndSettle();
    expect(answered, UiScope.oneHour);
  });

  // "This conversation" (Phase 6a Task 6): offered only where Rust says the card takes it.
  testWidgets('this_conversation_only_when_allowed', (tester) async {
    await pumpCard(tester, fsApproval());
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
    expect(durations(tester).selected, {UiScope.once});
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
    expect(find.byType(SegmentedButton<UiScope>), findsNothing);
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
    expect(find.byType(SegmentedButton<UiScope>), findsOneWidget);
    expect(durations(tester).selected, {UiScope.oneHour});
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
    expect(durations(tester).selected, {UiScope.once});
    await tester.tap(find.text('Allow'));
    await tester.pumpAndSettle();
    expect(answers, [(true, UiScope.once, UiReach.page)]);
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
        siteAllowed: false,
        localNetwork: false,
        usesKeys: [],
        choices: [],
        covered: [],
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
    expect(durations(tester).selected, {UiScope.once});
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

  testWidgets('no_keys_note_without_keys', (tester) async {
    await pumpCard(tester, googleApproval());
    expect(inCard(find.textContaining('saved key')), findsNothing);
    expect(inCard(find.byIcon(Icons.key_outlined)), findsNothing);
    await pumpCard(tester, fsApproval());
    expect(inCard(find.textContaining('saved key')), findsNothing);
    expect(inCard(find.byIcon(Icons.key_outlined)), findsNothing);
  });

  // Task 6: with Once picked, the site buttons grant 1 hour, and say so in Rust's words.
  testWidgets('site_button_shows_rust_label', (tester) async {
    final answers = <(bool, UiScope, UiReach)>[];
    await pumpCard(
      tester,
      googleHourApproval(),
      onAnswer: (a, s, r) async => answers.add((a, s, r)),
      size: const Size(400, 1200),
    );
    // The selector starts at 1 hour: the plain texts.
    expect(inCard(find.text('Allow site')), findsOneWidget);
    expect(inCard(find.text('Allow site and subdomains')), findsOneWidget);
    expect(inCard(find.text('Allow site for 1 hour')), findsNothing);
    await tester.tap(inCard(find.text('Once')));
    await tester.pumpAndSettle();
    expect(inCard(find.text('Allow site')), findsNothing);
    expect(inCard(find.text('Allow site and subdomains')), findsNothing);
    expect(inCard(find.text('Allow site for 1 hour')), findsOneWidget);
    expect(
      inCard(find.text('Allow site and subdomains for 1 hour')),
      findsOneWidget,
    );
    // Allow page keeps Once.
    expect(inCard(find.text('Allow page')), findsOneWidget);
    await tester.tap(inCard(find.text('Allow site for 1 hour')));
    await tester.pumpAndSettle();
    expect(answers, [(true, UiScope.once, UiReach.site)]);

    // The domain button too, on its own card.
    answers.clear();
    await pumpCard(
      tester,
      pageApproval(
        id: 'apr_google_2',
        tool: 'web_fetch',
        url: googleUrl,
        domain: 'google.com',
        siteLabel: 'Allow site for 1 hour',
        domainLabel: 'Allow site and subdomains for 1 hour',
      ),
      onAnswer: (a, s, r) async => answers.add((a, s, r)),
      size: const Size(400, 1200),
    );
    await tester.tap(inCard(find.text('Once')));
    await tester.pumpAndSettle();
    await tester.tap(inCard(find.text('Allow site and subdomains for 1 hour')));
    await tester.pumpAndSettle();
    expect(answers, [(true, UiScope.once, UiReach.siteAndSubdomains)]);

    // Back to Always: the plain texts again.
    await pumpCard(tester, googleHourApproval(), size: const Size(400, 1200));
    await tester.tap(inCard(find.text('Always')));
    await tester.pumpAndSettle();
    expect(inCard(find.text('Allow site')), findsOneWidget);
    expect(inCard(find.text('Allow site and subdomains')), findsOneWidget);

    // Without Rust's labels, Once keeps the plain texts.
    await pumpCard(tester, googleApproval(), size: const Size(400, 1200));
    await tester.tap(inCard(find.text('Once')));
    await tester.pumpAndSettle();
    expect(inCard(find.text('Allow site')), findsOneWidget);
    expect(inCard(find.text('Allow site and subdomains')), findsOneWidget);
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

  // W3 C4: the selector shows what will be granted; with Once, the site button says 1 hour.
  testWidgets('card_site_hour', (tester) async {
    await pumpCard(tester, googleHourApproval(), size: const Size(400, 900));
    await tester.tap(inCard(find.text('Once')));
    await tester.pumpAndSettle();
    expect(inCard(find.text('Allow site for 1 hour')), findsOneWidget);
    await expectLater(
      find.byType(ApprovalCard),
      matchesGoldenFile('goldens/card_site_hour.png'),
    );
  });
}
