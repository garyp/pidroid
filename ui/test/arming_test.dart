import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/settings/budget_page.dart';
import 'package:pidroid/settings/grants_page.dart';
import 'package:pidroid/settings/mcp_servers_page.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/approval_card.dart';
import 'package:pidroid/trusted/arming.dart';
import 'package:pidroid/trusted/review_card.dart';

import 'approval_card_test.dart' show pickerApproval;
import 'chat_fixtures.dart';
import 'fake_gateway.dart';

/// The card's Allow button (fsApproval's only Allow).
FilledButton allow(WidgetTester tester) => tester.widget<FilledButton>(
  // A hidden tab's card too.
  find.widgetWithText(FilledButton, 'Allow', skipOffstage: false),
);

bool armedNow(WidgetTester tester) => allow(tester).onPressed != null;

/// Hosts the card [approval] says, so a test can rebuild it in place.
Future<void> pumpLive(
  WidgetTester tester,
  ValueNotifier<UiApproval> approval, {
  required FakeHost host,
  List<bool>? answers,
}) async {
  tester.view.physicalSize = const Size(400, 800);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: SingleChildScrollView(
          child: ValueListenableBuilder<UiApproval>(
            valueListenable: approval,
            builder: (_, a, _) => ApprovalCard(
              approval: a,
              host: host,
              onAnswer: (allow, scope, reach) async => answers?.add(allow),
              onPick: (_, _) async {},
              onText: noText,
            ),
          ),
        ),
      ),
    ),
  );
}

/// The same approval as Rust sends it again: equal fields, new objects.
UiApproval resent(UiApproval a, {String? what}) => UiApproval(
  id: a.id,
  taskId: a.taskId,
  tool: a.tool,
  what: what ?? a.what,
  whatTool: a.whatTool,
  whatToolAt: a.whatToolAt,
  whatHost: a.whatHost,
  whatHostAt: a.whatHostAt,
  fields: [for (final f in a.fields) UiField(name: f.name, value: f.value)],
  agentSays: a.agentSays,
  createdMs: a.createdMs,
  onceAllowed: a.onceAllowed,
  conversationAllowed: a.conversationAllowed,
  alwaysAllowed: a.alwaysAllowed,
  siteAllowed: a.siteAllowed,
  localNetwork: a.localNetwork,
  domain: a.domain,
  usesKeys: [...a.usesKeys],
  keysNote: a.keysNote,
  lastingNote: a.lastingNote,
  choicesTitle: a.choicesTitle,
  choices: [...a.choices],
  covered: [...a.covered],
  maxPick: a.maxPick,
);

void main() {
  // W3 C2: a card that appears under a finger does not take that tap.
  testWidgets('tap_before_600ms_ignored', (tester) async {
    final answers = <bool>[];
    await pumpLive(
      tester,
      ValueNotifier(fsApproval()),
      host: FakeHost(),
      answers: answers,
    );
    expect(armedNow(tester), isFalse);
    await tester.tap(find.text('Allow'), warnIfMissed: false);
    await tester.pump(const Duration(milliseconds: 300));
    await tester.tap(find.text('Allow'), warnIfMissed: false);
    await tester.tap(find.text('Deny'), warnIfMissed: false);
    await tester.pump(const Duration(milliseconds: 250));
    await tester.tap(find.text('Allow'), warnIfMissed: false);
    await tester.pump();
    expect(answers, isEmpty);
    expect(armedNow(tester), isFalse);
  });

  testWidgets('tap_after_600ms_answers', (tester) async {
    final answers = <bool>[];
    await pumpLive(
      tester,
      ValueNotifier(fsApproval()),
      host: FakeHost(),
      answers: answers,
    );
    await tester.pump(Arming.delay);
    await tester.pump();
    expect(armedNow(tester), isTrue);
    await tester.tap(find.text('Allow'));
    await tester.pump();
    expect(answers, [true]);
  });

  // Review Focus 1 (Decision 14): only a change the user did not cause re-arms.
  testWidgets('rearm_only_on_content_change', (tester) async {
    final approval = ValueNotifier(fsApproval());
    await pumpLive(tester, approval, host: FakeHost());
    await tester.pump(Arming.delay);
    await tester.pumpAndSettle();
    expect(armedNow(tester), isTrue);

    // Rust sends the same approval again (new objects, same fields): still armed.
    approval.value = resent(approval.value);
    await tester.pump();
    expect(armedNow(tester), isTrue);

    // The user picks a duration: still armed.
    await tester.tap(find.text('Always'));
    await tester.pump();
    expect(armedNow(tester), isTrue);
    await tester.pumpAndSettle();
    expect(armedNow(tester), isTrue);

    // Rust changes what the card says: disarmed, then armed again after the delay.
    approval.value = resent(
      approval.value,
      what: 'write wants to write files at /files/other.md',
    );
    await tester.pump();
    expect(armedNow(tester), isFalse);
    await tester.pump(const Duration(milliseconds: 500));
    expect(armedNow(tester), isFalse);
    await tester.pump(const Duration(milliseconds: 150));
    await tester.pump();
    expect(armedNow(tester), isTrue);
  });

  testWidgets('rotation_does_not_rearm', (tester) async {
    await pumpLive(tester, ValueNotifier(fsApproval()), host: FakeHost());
    await tester.pump(Arming.delay);
    await tester.pumpAndSettle();
    expect(armedNow(tester), isTrue);
    tester.view.physicalSize = const Size(800, 400);
    await tester.pump();
    expect(armedNow(tester), isTrue);
    tester.view.physicalSize = const Size(400, 800);
    await tester.pump();
    expect(armedNow(tester), isTrue);
  });

  // "Fully on screen": a card partly scrolled off waits until it shows whole.
  testWidgets('partly_shown_card_waits', (tester) async {
    tester.view.physicalSize = const Size(400, 600);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final scroll = ScrollController();
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            controller: scroll,
            child: Column(
              children: [
                const SizedBox(height: 500),
                ApprovalCard(
                  approval: fsApproval(),
                  host: FakeHost(),
                  onAnswer: (_, _, _) async {},
                  onPick: (_, _) async {},
                  onText: noText,
                ),
                const SizedBox(height: 500),
              ],
            ),
          ),
        ),
      ),
    );
    await tester.pump(const Duration(seconds: 2));
    expect(armedNow(tester), isFalse);
    scroll.jumpTo(400);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 500));
    expect(armedNow(tester), isFalse);
    await tester.pump(const Duration(milliseconds: 150));
    await tester.pump();
    expect(armedNow(tester), isTrue);
  });

  // A card in a hidden tab (the shell keeps tabs built) is not on screen.
  testWidgets('hidden_tab_card_waits', (tester) async {
    final tab = ValueNotifier(0);
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: ValueListenableBuilder<int>(
            valueListenable: tab,
            builder: (_, i, _) => IndexedStack(
              index: i,
              children: [
                const Text('Chat'),
                SingleChildScrollView(
                  child: ApprovalCard(
                    approval: fsApproval(),
                    host: FakeHost(),
                    onAnswer: (_, _, _) async {},
                    onPick: (_, _) async {},
                    onText: noText,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
    await tester.pump(const Duration(seconds: 2));
    expect(armedNow(tester), isFalse);
    tab.value = 1;
    await tester.pump();
    expect(armedNow(tester), isFalse);
    await tester.pump(Arming.delay);
    await tester.pump();
    expect(armedNow(tester), isTrue);
  });

  // Review Focus 2: the shield is on exactly while a card is on screen.
  testWidgets('shield_released_on_dispose', (tester) async {
    final host = FakeHost();
    await pumpLive(tester, ValueNotifier(fsApproval()), host: host);
    expect(host.shieldCalls, ['setCardShield(true)']);
    await tester.pumpWidget(const SizedBox());
    expect(host.shieldCalls, ['setCardShield(true)', 'setCardShield(false)']);
  });

  testWidgets('shield_refcount_two_cards', (tester) async {
    final host = FakeHost();
    final shown = ValueNotifier({'a', 'b'});
    Widget card(String id) => ApprovalCard(
      key: ValueKey(id),
      approval: fsApproval(id: id),
      host: host,
      onAnswer: (_, _, _) async {},
      onPick: (_, _) async {},
      onText: noText,
    );
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            child: ValueListenableBuilder<Set<String>>(
              valueListenable: shown,
              builder: (_, ids, _) =>
                  Column(children: [for (final id in ids) card(id)]),
            ),
          ),
        ),
      ),
    );
    expect(host.shieldCalls, ['setCardShield(true)']);
    shown.value = {'b'};
    await tester.pump();
    expect(host.shieldCalls, ['setCardShield(true)'], reason: 'b still shows');
    shown.value = {};
    await tester.pump();
    expect(host.shieldCalls, ['setCardShield(true)', 'setCardShield(false)']);
    shown.value = {'c'};
    await tester.pump();
    expect(host.shieldCalls, [
      'setCardShield(true)',
      'setCardShield(false)',
      'setCardShield(true)',
    ]);
  });

  // Decision 15 (amended), F5: the Settings pages that grant or raise something hold it too.
  testWidgets('shield_held_on_grant_pages', (tester) async {
    tester.view.physicalSize = const Size(800, 1600);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final host = FakeHost();
    final gateway = FakeGateway()
      ..nextMcpServers = [
        const UiMcpServer(
          name: 'docs',
          url: 'https://docs.example/mcp',
          description: 'About docs',
          on_: true,
          localNetwork: false,
          readOnlyAuto: false,
          hasToken: false,
          state: 'connected',
          tools: [],
          readOnlyTools: [],
          instructionsMore: 0,
          skipped: 0,
          kind: 'http',
          authKind: 'none',
        ),
      ];
    final pages = <String, WidgetBuilder>{
      'Budget': (_) => BudgetPage(gateway: gateway, host: host),
      'Grants': (_) => GrantsPage(gateway: gateway, host: host),
      'MCP': (_) => McpServersPage(gateway: gateway, host: host),
    };
    await tester.pumpWidget(
      MaterialApp(
        home: Builder(
          builder: (context) => Scaffold(
            body: Column(
              children: [
                for (final MapEntry(:key, :value) in pages.entries)
                  TextButton(
                    onPressed: () =>
                        Navigator.of(context)
                            .push(MaterialPageRoute<void>(builder: value)),
                    child: Text('open $key'),
                  ),
              ],
            ),
          ),
        ),
      ),
    );
    Future<void> back() async {
      tester.state<NavigatorState>(find.byType(Navigator)).pop();
      await tester.pumpAndSettle();
    }

    for (final name in ['Budget', 'Grants']) {
      host.calls.clear();
      await tester.tap(find.text('open $name'));
      await tester.pumpAndSettle();
      expect(host.shieldCalls, ['setCardShield(true)'], reason: name);
      await back();
      expect(host.shieldCalls, [
        'setCardShield(true)',
        'setCardShield(false)',
      ], reason: name);
    }

    // The server list does not grant; the server view (its read-only toggle) does.
    host.calls.clear();
    await tester.tap(find.text('open MCP'));
    await tester.pumpAndSettle();
    expect(host.shieldCalls, isEmpty);
    await tester.tap(find.text('docs'));
    await tester.pumpAndSettle();
    expect(find.byType(McpServerView), findsOneWidget);
    expect(host.shieldCalls, ['setCardShield(true)']);
    await back();
    expect(host.shieldCalls, ['setCardShield(true)', 'setCardShield(false)']);
    await back();
    expect(host.shieldCalls, ['setCardShield(true)', 'setCardShield(false)']);
  });

  // D15 (review I1): the shell keeps hidden tabs built; a card there holds no shield.
  testWidgets('shield_follows_tab', (tester) async {
    final host = FakeHost();
    final tab = ValueNotifier(0);
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: ValueListenableBuilder<int>(
            valueListenable: tab,
            builder: (_, i, _) => IndexedStack(
              index: i,
              children: [
                const Text('Chat'),
                SingleChildScrollView(
                  child: ApprovalCard(
                    approval: fsApproval(),
                    host: host,
                    onAnswer: (_, _, _) async {},
                    onPick: (_, _) async {},
                    onText: noText,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
    await tester.pump();
    expect(host.shieldCalls, isEmpty);
    tab.value = 1;
    await tester.pump();
    expect(host.shieldCalls, ['setCardShield(true)']);
    tab.value = 0;
    await tester.pump();
    expect(host.shieldCalls, ['setCardShield(true)', 'setCardShield(false)']);
    tab.value = 1;
    await tester.pump();
    await tester.pumpWidget(const SizedBox());
    expect(host.shieldCalls, [
      'setCardShield(true)',
      'setCardShield(false)',
      'setCardShield(true)',
      'setCardShield(false)',
    ]);
  });

  // A card under another route is not on screen: it does not arm, and gives up the shield.
  testWidgets('card_under_route_does_not_arm', (tester) async {
    final host = FakeHost();
    await pumpLive(tester, ValueNotifier(fsApproval()), host: host);
    final nav = tester.state<NavigatorState>(find.byType(Navigator));
    unawaited(
      nav.push(
        MaterialPageRoute<void>(
          builder: (_) => const Scaffold(body: Text('Other')),
        ),
      ),
    );
    await tester.pumpAndSettle();
    await tester.pump(const Duration(seconds: 2));
    expect(armedNow(tester), isFalse);
    expect(host.shieldCalls, ['setCardShield(true)', 'setCardShield(false)']);
    nav.pop();
    await tester.pumpAndSettle();
    expect(host.shieldCalls.last, 'setCardShield(true)');
    await tester.pump(Arming.delay);
    await tester.pump();
    expect(armedNow(tester), isTrue);
  });

  // Review M1: the count starts once the card's route has finished coming in.
  testWidgets('countdown_waits_for_route_entrance', (tester) async {
    await tester.pumpWidget(
      MaterialApp(home: const Scaffold(body: Text('Home'))),
    );
    final nav = tester.state<NavigatorState>(find.byType(Navigator));
    unawaited(
      nav.push(
        MaterialPageRoute<void>(
          builder: (_) => Scaffold(
            body: SingleChildScrollView(
              child: ApprovalCard(
                approval: fsApproval(),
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
    await tester.pump(); // The entrance starts.
    await tester.pump(
      Arming.delay,
    ); // It has ended by now; the count only starts here.
    await tester.pump();
    expect(armedNow(tester), isFalse);
    await tester.pump(Arming.delay);
    await tester.pump();
    expect(armedNow(tester), isTrue);
  });

  // Review M2: no arming while the app is not resumed; the count starts again on return.
  testWidgets('countdown_stops_when_app_not_resumed', (tester) async {
    addTearDown(
      () => tester.binding.handleAppLifecycleStateChanged(
        AppLifecycleState.resumed,
      ),
    );
    await pumpLive(tester, ValueNotifier(fsApproval()), host: FakeHost());
    await tester.pump(const Duration(milliseconds: 300));
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.inactive);
    await tester.pump(const Duration(seconds: 2));
    expect(armedNow(tester), isFalse);
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
    await tester.pump(); // The first frame back starts a fresh count.
    await tester.pump(const Duration(milliseconds: 500));
    expect(armedNow(tester), isFalse);
    await tester.pump(const Duration(milliseconds: 150));
    await tester.pump();
    expect(armedNow(tester), isTrue);
  });

  // Ruling (review M6): the duration choice is closed until the card arms too.
  testWidgets('duration_selector_disabled_before_arming', (tester) async {
    await pumpLive(tester, ValueNotifier(fsApproval()), host: FakeHost());
    ChoiceChip chip(String key) =>
        tester.widget<ChoiceChip>(find.byKey(ValueKey(key)));
    expect(chip('scope-always').onSelected, isNull);
    await tester.tap(find.text('Always'), warnIfMissed: false);
    await tester.pump();
    expect(chip('scope-once').selected, isTrue);
    expect(chip('scope-always').selected, isFalse);
    await tester.pump(Arming.delay);
    await tester.pump();
    expect(chip('scope-always').onSelected, isNotNull);
  });

  // Ruling (review M6): a card taller than its scroll area arms once it fills it.
  testWidgets('tall_card_arms_when_it_fills', (tester) async {
    tester.view.physicalSize = const Size(400, 300);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final scroll = ScrollController();
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            controller: scroll,
            child: Column(
              children: [
                const SizedBox(height: 250),
                ArmedButtons(
                  key: const ValueKey('card'),
                  contentKey: 1,
                  builder: (context, armed, _) => SizedBox(
                    height: 500,
                    child: FilledButton(
                      onPressed: armed ? () {} : null,
                      child: const Text('Allow'),
                    ),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
    await tester.pump(const Duration(seconds: 2));
    expect(armedNow(tester), isFalse, reason: 'only its top shows');
    final cardTop = tester.getTopLeft(find.byKey(const ValueKey('card'))).dy;
    expect(
      tester.getSize(find.byKey(const ValueKey('card'))).height,
      greaterThan(300),
    );
    scroll.jumpTo(cardTop + 20); // The card fills the screen; its top is off.
    await tester.pump();
    await tester.pump(Arming.delay);
    await tester.pump();
    expect(armedNow(tester), isTrue);
  });

  // Scrolled to its end, a tall card stops short of filling the space: the list's padding, or
  // what a conversation holds under it, shows below the buttons.
  testWidgets('tall_card_arms_at_its_end', (tester) async {
    tester.view.physicalSize = const Size(400, 300);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final scroll = ScrollController();
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            controller: scroll,
            child: Column(
              children: [
                ApprovalCard(
                  approval: fsApproval(),
                  host: FakeHost(),
                  onAnswer: (_, _, _) async {},
                  onPick: (_, _) async {},
                  onText: noText,
                ),
                const SizedBox(height: 500),
              ],
            ),
          ),
        ),
      ),
    );
    await tester.pump();
    final height = tester.getSize(find.byType(ApprovalCard)).height;
    expect(height, greaterThan(300));
    // Only its last third of the screen shows: the rest is what follows it.
    scroll.jumpTo(height - 100);
    await tester.pump();
    await tester.pump(const Duration(seconds: 2));
    expect(armedNow(tester), isFalse, reason: 'a sliver of the card');
    scroll.jumpTo(height - 280); // Its end, with a little below.
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 500));
    expect(armedNow(tester), isFalse, reason: 'it has just moved there');
    await tester.pump(const Duration(milliseconds: 150));
    await tester.pump();
    expect(armedNow(tester), isTrue);
  });

  /// Pumps `card` at the end of a scroll on a short screen, as a chat lands on it.
  Future<void> pumpAtEnd(WidgetTester tester, Widget card) async {
    tester.view.physicalSize = const Size(400, 300);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final scroll = ScrollController();
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            controller: scroll,
            child: Column(children: [card, const SizedBox(height: 20)]),
          ),
        ),
      ),
    );
    for (var i = 0; i < 3; i++) {
      scroll.jumpTo(scroll.position.maxScrollExtent);
      await tester.pump();
    }
    await tester.pump(Arming.delay);
    await tester.pump();
  }

  testWidgets('a_tall_approval_card_says_its_line_once', (tester) async {
    final approval = fsApproval();
    await pumpAtEnd(
      tester,
      ApprovalCard(
        approval: approval,
        host: FakeHost(),
        onAnswer: (_, _, _) async {},
        onPick: (_, _) async {},
        onText: noText,
      ),
    );
    expect(armedNow(tester), isTrue);
    expect(find.textContaining(approval.what), findsOneWidget);
  });

  testWidgets('a_tall_install_card_says_what_it_installs_once', (tester) async {
    final p = updateProposal();
    await pumpAtEnd(
      tester,
      ReviewCard(review: p, gateway: FakeGateway(), host: FakeHost()),
    );
    final install = find.widgetWithText(FilledButton, 'Install');
    expect(tester.widget<FilledButton>(install).onPressed, isNotNull);
    final once = [
      p.title,
      for (final s in p.sections)
        for (final l in s.lines) l.text,
    ];
    for (final text in once) {
      expect(find.textContaining(text), findsOneWidget);
    }
  });

  // Ticked items may be above the screen, and Allow grants them.
  testWidgets('a_tall_picker_card_counts_its_ticks_by_the_buttons', (
    tester,
  ) async {
    await pumpAtEnd(
      tester,
      ApprovalCard(
        approval: pickerApproval(),
        host: FakeHost(),
        onAnswer: (_, _, _) async {},
        onPick: (_, _) async {},
        onText: noText,
      ),
    );
    expect(armedNow(tester), isTrue);
    final count = find.textContaining('Items selected: ');
    expect(count, findsOneWidget);
    expect(tester.getRect(count).top, greaterThanOrEqualTo(0));
    expect(tester.getRect(count).bottom, lessThanOrEqualTo(300));
  });

  testWidgets('a_picker_card_that_fits_counts_nothing', (tester) async {
    tester.view.physicalSize = const Size(400, 2000);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            child: ApprovalCard(
              approval: pickerApproval(),
              host: FakeHost(),
              onAnswer: (_, _, _) async {},
              onPick: (_, _) async {},
              onText: noText,
            ),
          ),
        ),
      ),
    );
    await tester.pump();
    await tester.pump(Arming.delay);
    expect(find.textContaining('Items selected'), findsNothing);
  });

  testWidgets('a_tall_card_without_the_opt_in_does_not_arm_at_its_end', (
    tester,
  ) async {
    var armed = false;
    await pumpAtEnd(
      tester,
      ArmedButtons(
        contentKey: 1,
        builder: (context, a, _) {
          armed = a;
          return const SizedBox(width: 100, height: 500);
        },
      ),
    );
    expect(armed, isFalse);
  });

  // A card whose answers count only at its end: filling the screen above it is not enough.
  testWidgets('a_tall_card_does_not_arm_above_its_end', (tester) async {
    tester.view.physicalSize = const Size(400, 300);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final scroll = ScrollController();
    var armed = false;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            controller: scroll,
            child: ArmedButtons(
              contentKey: 1,
              armsAtEnd: true,
              builder: (context, a, _) {
                armed = a;
                return const SizedBox(width: 100, height: 700);
              },
            ),
          ),
        ),
      ),
    );
    await tester.pump();
    scroll.jumpTo(200); // It fills the screen; its end is 200 below.
    await tester.pump();
    await tester.pump(const Duration(seconds: 2));
    await tester.pump();
    expect(armed, isFalse);
    scroll.jumpTo(scroll.position.maxScrollExtent);
    await tester.pump();
    await tester.pump(Arming.delay);
    await tester.pump();
    expect(armed, isTrue);
  });

  testWidgets('a_card_a_fraction_taller_than_its_space_still_arms', (
    tester,
  ) async {
    tester.view.physicalSize = const Size(400, 300);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    var armed = false;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            child: ArmedButtons(
              contentKey: 1,
              armsAtEnd: true,
              builder: (context, a, _) {
                armed = a;
                return const SizedBox(width: 100, height: 300.25);
              },
            ),
          ),
        ),
      ),
    );
    await tester.pump();
    await tester.pump(Arming.delay);
    await tester.pump();
    expect(armed, isTrue);
  });
}
