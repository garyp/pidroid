import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/composer.dart';
import 'package:pidroid/host.dart' show HostError;
import 'package:pidroid/settings/providers_page.dart';
import 'package:pidroid/settings/whats_new_page.dart';
import 'package:pidroid/shell.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'chat_fixtures.dart';
import 'drawer_helpers.dart';
import 'fake_gateway.dart';

Future<void> openChat(WidgetTester tester) => goTo(tester, 'Chat');

const tripAndGroceries = [
  UiConversationMeta(
    id: '1',
    title: 'Trip **plans**',
    createdMs: 0,
    updatedMs: 0,
    pinned: false,
    archived: false,
    waiting: false,
  ),
  UiConversationMeta(
    id: '2',
    title: 'Groceries',
    createdMs: 0,
    updatedMs: 0,
    pinned: false,
    archived: false,
    waiting: false,
  ),
];

UiInbox twoApprovals() => inboxOf(
  approvals: [
    for (final id in ['a1', 'a2'])
      UiApproval(
        id: id,
        taskId: 't',
        tool: 'write',
        what: 'write wants to write files at /files/d',
        whatTool: 'write',
        whatToolAt: 0,
        whatHostAt: 0,
        fields: const [],
        createdMs: 0,
        onceAllowed: true,
        conversationAllowed: false,
        alwaysAllowed: true,
        siteAllowed: false,
        localNetwork: false,
        usesKeys: const [],
        choices: const [],
        covered: const [],
        maxPick: 0,
      ),
  ],
  notices: const [],
  reviews: const [],
  skills: const [],
);

void main() {
  testWidgets('run_notice_shows_snackbar_naming_extension', (tester) async {
    final gateway = FakeGateway();
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await openChat(tester);
    gateway.runNoticesController.add(
      const UiRunNotice(
        conversationId: '7',
        ext: 'tapper',
        level: 'error',
        message: 'Failed: kaput',
      ),
    );
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 750));
    expect(find.byType(SnackBar), findsOneWidget);
    expect(find.text('tapper: Failed: kaput'), findsOneWidget);
    // Transient: it goes away by itself.
    await tester.pump(const Duration(seconds: 10));
    await tester.pumpAndSettle();
    expect(find.text('tapper: Failed: kaput'), findsNothing);
  });

  testWidgets('run_notice_naming_no_extension_is_the_text_alone', (
    tester,
  ) async {
    final gateway = FakeGateway();
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await openChat(tester);
    gateway.runNoticesController.add(
      const UiRunNotice(
        conversationId: '7',
        ext: '',
        level: 'error',
        message: "An extension's action didn't run. Try again.",
      ),
    );
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 750));
    expect(
      find.text("An extension's action didn't run. Try again."),
      findsOneWidget,
    );
  });

  testWidgets('shows_status_and_error', (tester) async {
    final gateway = FakeGateway();
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    gateway.pushStatus(
      const UiStatus(status: 'failed', error: 'boom', service: false),
    );
    await openChat(tester);
    expect(find.textContaining('PiDroid: failed'), findsOneWidget);
    expect(find.textContaining('boom'), findsOneWidget);
  });

  testWidgets('chat_with_no_provider_asks_for_one', (tester) async {
    final gateway = FakeGateway()
      ..current = const UiStatus(status: 'running', service: false)
      ..usableProvider = false;
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    gateway.conversationController.add(conversation([], conversationId: ''));
    await openChat(tester);
    await tester.pumpAndSettle();
    const prompt = 'Add a model provider to start chatting.';
    expect(find.text(prompt), findsOneWidget);
    expect(find.byType(Composer), findsNothing);

    // Back from Providers with a provider usable, Chat takes a message again.
    await tester.tap(find.widgetWithText(FilledButton, 'Add a provider'));
    await tester.pumpAndSettle();
    expect(find.byType(ProvidersPage), findsOneWidget);
    gateway.usableProvider = true;
    tester.state<NavigatorState>(find.byType(Navigator).first).pop();
    await tester.pumpAndSettle();
    expect(find.text(prompt), findsNothing);
    expect(find.byType(Composer), findsOneWidget);
  });

  // A browser sign-in stores its key while no page of PiDroid's closes: Chat learns of it from
  // the Inbox Rust republishes on every stored credential, and on return to the app.
  for (final (name, signal) in [
    (
      'the_inbox_changes',
      (WidgetTester t, FakeGateway g) async {
        g.inboxController.add(twoApprovals());
      },
    ),
    (
      'the_app_resumes',
      (WidgetTester t, FakeGateway g) async {
        t.binding.handleAppLifecycleStateChanged(AppLifecycleState.inactive);
        t.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
      },
    ),
  ]) {
    testWidgets('chat_finds_a_sign_in_when_$name', (tester) async {
      final gateway = FakeGateway()
        ..current = const UiStatus(status: 'running', service: false)
        ..usableProvider = false;
      await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
      gateway.conversationController.add(conversation([], conversationId: ''));
      await openChat(tester);
      await tester.pumpAndSettle();
      expect(find.byType(Composer), findsNothing);

      gateway.usableProvider = true;
      await signal(tester, gateway);
      await tester.pumpAndSettle();
      expect(find.byType(Composer), findsOneWidget);
    });
  }

  testWidgets('follows_status_stream', (tester) async {
    final gateway = FakeGateway();
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await openChat(tester);
    gateway.pushStatus(const UiStatus(status: 'starting', service: false));
    await tester.pump();
    expect(find.text('Starting…'), findsOneWidget);
    gateway.pushStatus(const UiStatus(status: 'running', service: true));
    await tester.pump();
    expect(find.text('Starting…'), findsNothing);
  });

  testWidgets('shows_init_failure_and_resubscribes', (tester) async {
    final gateway = FakeGateway()
      ..detached = const UiError(
        code: 'not_running',
        message: "PiDroid's core did not start: keys: unwrap failed",
      );
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await openChat(tester);
    expect(find.textContaining('keys: unwrap failed'), findsOneWidget);
    expect(find.textContaining('not initialized'), findsNothing);

    // The core comes up: the next resume resubscribes.
    gateway
      ..detached = null
      ..current = const UiStatus(status: 'starting', service: false);
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.inactive);
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
    await tester.pump();
    expect(find.text('Starting…'), findsOneWidget);
    expect(find.textContaining('keys: unwrap failed'), findsNothing);
    gateway.pushStatus(const UiStatus(status: 'paused', service: false));
    await tester.pump();
    expect(find.text('PiDroid: paused'), findsOneWidget);
  });

  testWidgets('drawer_has_destinations_and_conversations', (tester) async {
    final gateway = FakeGateway()
      ..current = const UiStatus(status: 'running', service: true);
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    expect(find.byType(NavigationBar), findsNothing);
    await openDrawer(tester);
    gateway.conversationsController.add(tripAndGroceries);
    await tester.pump();
    final drawer = find.byType(NavigationDrawer);
    for (final label in [
      'Home',
      'Inbox',
      'Chats',
      'Settings',
      'New conversation',
    ]) {
      expect(
        find.descendant(of: drawer, matching: find.text(label)),
        findsOneWidget,
      );
    }
    // The search is the full-screen list's.
    expect(
      find.descendant(of: drawer, matching: find.byType(SearchBar)),
      findsNothing,
    );
    // The titles are the runtime's text: plain, in the agent box.
    for (final title in ['Trip **plans**', 'Groceries']) {
      final row = find.descendant(of: drawer, matching: find.text(title));
      expect(row, findsOneWidget);
      expect(
        find.ancestor(of: row, matching: find.byType(AgentContentFrame)),
        findsOneWidget,
      );
    }
  });

  testWidgets('drawer_row_shows_waiting_badge', (tester) async {
    final gateway = FakeGateway()
      ..current = const UiStatus(status: 'running', service: true);
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await openDrawer(tester);
    UiConversationMeta row(UiConversationMeta m, {required bool waiting}) =>
        UiConversationMeta(
          id: m.id,
          title: m.title,
          createdMs: m.createdMs,
          updatedMs: m.updatedMs,
          pinned: m.pinned,
          archived: m.archived,
          waiting: waiting,
        );
    final badge = find.byWidgetPredicate(
      (w) => w is Icon && w.semanticLabel == 'Waiting for you',
    );
    gateway.conversationsController.add(tripAndGroceries);
    await tester.pump();
    expect(badge, findsNothing);
    // One row waits: only it carries the badge.
    gateway.conversationsController.add([
      tripAndGroceries[0],
      row(tripAndGroceries[1], waiting: true),
    ]);
    await tester.pump();
    expect(badge, findsOneWidget);
    expect(
      find.descendant(
        of: find.widgetWithText(ListTile, 'Groceries'),
        matching: badge,
      ),
      findsOneWidget,
    );
    // Answered: the badge goes without a reload.
    gateway.conversationsController.add(tripAndGroceries);
    await tester.pump();
    expect(badge, findsNothing);
  });

  testWidgets('hamburger_badge_counts_approvals', (tester) async {
    final gateway = FakeGateway();
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    gateway.inboxController.add(twoApprovals());
    await tester.pump();
    final hamburger = find.ancestor(
      of: find.byType(DrawerButton),
      matching: find.byType(Badge),
    );
    expect(
      find.descendant(of: hamburger, matching: find.text('2')),
      findsOneWidget,
    );
    await openDrawer(tester);
    expect(
      find.descendant(
        of: find.byType(NavigationDrawer),
        matching: find.text('2'),
      ),
      findsOneWidget,
    );
  });

  testWidgets('settings_badge_shows_while_changes_wait_to_be_checked', (
    tester,
  ) async {
    final gateway = FakeGateway()
      ..nextJsGenerations = const [
        UiJsGeneration(
          id: 1,
          createdMs: 0,
          description: 'First change',
          active: false,
          waiting: true,
        ),
      ];
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await openDrawer(tester);
    final badge = find.byKey(const ValueKey('settings-badge'));
    expect(tester.widget<Badge>(badge.first).isLabelVisible, isTrue);
  });

  testWidgets('inbox_card_row_opens_its_conversation', (tester) async {
    final gateway = FakeGateway();
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await goTo(tester, 'Inbox');
    gateway.inboxController.add(
      inboxOf(
        approvals: [fsApproval(conversationId: '5')],
        notices: const [],
        reviews: const [],
        skills: const [],
      ),
    );
    gateway.conversationsController.add(const [
      UiConversationMeta(
        id: '5',
        title: 'Trip planning',
        createdMs: 0,
        updatedMs: 0,
        pinned: false,
        archived: false,
        waiting: false,
      ),
    ]);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Trip planning'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('openConversation(5)'));
    // Chat takes the Inbox's place.
    expect(appBarText('Inbox'), findsNothing);
    expect(find.byTooltip('Send'), findsOneWidget);
  });

  testWidgets('settings_has_no_composer', (tester) async {
    await tester.pumpWidget(
      PidroidApp(gateway: FakeGateway(), host: FakeHost()),
    );
    expect(find.byTooltip('Send'), findsOneWidget);
    await goTo(tester, 'Settings');
    expect(appBarText('Settings'), findsOneWidget);
    expect(find.byTooltip('Send'), findsNothing);
  });

  testWidgets('whats_new_opens_after_an_update', (tester) async {
    final host = FakeHost()..nextWhatsNew = true;
    await tester.pumpWidget(PidroidApp(gateway: FakeGateway(), host: host));
    await tester.pumpAndSettle();
    expect(find.byType(WhatsNewPage), findsOneWidget);
    await tester.pageBack();
    await tester.pumpAndSettle();
    expect(find.byType(WhatsNewPage), findsNothing);
    expect(find.byType(PidroidShell), findsOneWidget);
  });

  testWidgets('whats_new_stays_closed_otherwise', (tester) async {
    final host = FakeHost();
    await tester.pumpWidget(PidroidApp(gateway: FakeGateway(), host: host));
    await tester.pumpAndSettle();
    expect(host.whatsNewAsked, 1);
    expect(find.byType(WhatsNewPage), findsNothing);
  });

  // The route is where the user asked to go; the page waits for a plain launch.
  testWidgets('whats_new_waits_when_the_launch_has_a_route', (tester) async {
    final host = FakeHost()
      ..nextWhatsNew = true
      ..pendingRoute = 'inbox';
    await tester.pumpWidget(PidroidApp(gateway: FakeGateway(), host: host));
    await tester.pumpAndSettle();
    expect(host.whatsNewAsked, 0);
    expect(find.byType(WhatsNewPage), findsNothing);
  });

  testWidgets('whats_new_failure_leaves_the_app_usable', (tester) async {
    final host = FakeHost()..whatsNewError = HostError('broken');
    await tester.pumpWidget(PidroidApp(gateway: FakeGateway(), host: host));
    await tester.pumpAndSettle();
    expect(find.byType(WhatsNewPage), findsNothing);
    expect(tester.takeException(), isNull);
  });

  testWidgets('inbox_route_selects_inbox', (tester) async {
    final host = FakeHost()..pendingRoute = 'inbox';
    await tester.pumpWidget(PidroidApp(gateway: FakeGateway(), host: host));
    await tester.pump();
    expect(appBarText('Inbox'), findsOneWidget);
    expect(host.pendingRoute, isNull);
    await openDrawer(tester);
    final drawer = tester.widget<NavigationDrawer>(
      find.byType(NavigationDrawer),
    );
    expect(drawer.selectedIndex, 1);
  });

  // Review Focus 4: a route (a notification) arrives while the drawer is open.
  testWidgets('inbox_route_closes_drawer', (tester) async {
    final host = FakeHost();
    await tester.pumpWidget(PidroidApp(gateway: FakeGateway(), host: host));
    await openDrawer(tester);
    expect(find.byType(NavigationDrawer), findsOneWidget);
    host.routeController.add('inbox');
    await tester.pumpAndSettle();
    expect(find.byType(NavigationDrawer), findsNothing);
    expect(appBarText('Inbox'), findsOneWidget);
  });

  testWidgets('tap_route_opens_conversation_and_signals_the_task', (
    tester,
  ) async {
    final host = FakeHost()..pendingRoute = 'tap:42:0123456789abcdef:c1';
    final gateway = FakeGateway()
      ..current = const UiStatus(status: 'running', service: false);
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: host));
    await tester.pump();
    expect(host.pendingRoute, isNull);
    expect(
      gateway.calls,
      containsAllInOrder([
        'notificationTapped(42, 0123456789abcdef)',
        'openConversation(c1)',
      ]),
    );
    // A refused tap (a malformed route) neither signals nor opens anything.
    host.routeController.add('tap:x:0123456789abcdef:c1');
    host.routeController.add('tap:42:short:c1');
    await tester.pumpAndSettle();
    expect(gateway.calls.where((c) => c.startsWith('notificationTapped')), [
      'notificationTapped(42, 0123456789abcdef)',
    ]);
    // A signal that fails still opens the conversation.
    gateway.failOn['notificationTapped'] = const UiError(
      code: 'invalid',
      message: 'bad tap',
    );
    host.routeController.add('tap:43:abcdefghijklmnop:c2');
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('openConversation(c2)'));
  });

  testWidgets('tap_waits_for_the_core_and_is_sent_once', (tester) async {
    final host = FakeHost()..pendingRoute = 'tap:42:0123456789abcdef:c1';
    final gateway = FakeGateway()
      ..current = const UiStatus(status: 'starting', service: false);
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: host));
    await tester.pump();
    expect(gateway.calls.where((c) => c.startsWith('notificationTapped')), []);
    gateway.pushStatus(const UiStatus(status: 'running', service: false));
    await tester.pump();
    gateway.pushStatus(const UiStatus(status: 'running', service: false));
    await tester.pumpAndSettle();
    expect(gateway.calls.where((c) => c.startsWith('notificationTapped')), [
      'notificationTapped(42, 0123456789abcdef)',
    ]);
  });

  testWidgets('chat_route_opens_conversation', (tester) async {
    final host = FakeHost()..pendingRoute = 'chat:c1';
    final gateway = FakeGateway();
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: host));
    await tester.pump();
    expect(host.pendingRoute, isNull);
    expect(gateway.calls, contains('openConversation(c1)'));
    await openDrawer(tester);
    expect(
      tester
          .widget<NavigationDrawer>(find.byType(NavigationDrawer))
          .selectedIndex,
      2,
    );
    // From Home with the drawer open, the route shows the conversation and closes it.
    await tester.tap(inDrawer('Home'));
    await tester.pumpAndSettle();
    await openDrawer(tester);
    host.routeController.add('chat:c1');
    await tester.pumpAndSettle();
    expect(find.byType(NavigationDrawer), findsNothing);
    expect(appBarText('Home'), findsNothing);
    // A refused id (not listed) changes nothing else.
    gateway.failOn['openConversation'] = const UiError(
      code: 'invalid',
      message: 'no such conversation',
    );
    host.routeController.add('chat:999');
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('openConversation(999)'));
    await openDrawer(tester);
    expect(
      tester
          .widget<NavigationDrawer>(find.byType(NavigationDrawer))
          .selectedIndex,
      2,
    );
    // A route that is not a conversation id changes nothing.
    await tester.tap(inDrawer('Settings'));
    await tester.pumpAndSettle();
    host.routeController.add('chat:../x');
    await tester.pumpAndSettle();
    expect(appBarText('Settings'), findsOneWidget);
    expect(gateway.calls.where((c) => c.startsWith('openConversation')), [
      'openConversation(c1)',
      'openConversation(c1)',
      'openConversation(999)',
    ]);
  });

  testWidgets('inbox_route_closes_open_pages', (tester) async {
    final host = FakeHost();
    await tester.pumpWidget(PidroidApp(gateway: FakeGateway(), host: host));
    await tester.pump();
    await goTo(tester, 'Settings');
    await tester.tap(find.text('Providers'));
    await tester.pumpAndSettle();
    expect(find.byType(ProvidersPage), findsOneWidget);
    host.routeController.add('inbox');
    await tester.pumpAndSettle();
    expect(appBarText('Inbox'), findsOneWidget);
    expect(find.byType(ProvidersPage), findsNothing);
  });

  testWidgets('refused_submit_restores_text', (tester) async {
    final gateway = FakeGateway()
      ..failOn['submit'] = const UiError(
        code: 'not_running',
        message: 'PiDroid is not running.',
      );
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await tester.pump();
    await tester.enterText(find.byType(TextField), 'hello there');
    await tester.tap(find.byTooltip('Send'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('submit(hello there)'));
    expect(find.text('PiDroid is not running.'), findsOneWidget);
    final field = tester.widget<TextField>(find.byType(TextField));
    expect(field.controller!.text, 'hello there');
  });

  testWidgets('answered_submit_keeps_composer_empty', (tester) async {
    final gateway = FakeGateway();
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await tester.pump();
    await tester.enterText(find.byType(TextField), 'hello');
    await tester.tap(find.byTooltip('Send'));
    await tester.pumpAndSettle();
    final field = tester.widget<TextField>(find.byType(TextField));
    expect(field.controller!.text, isEmpty);
  });

  testWidgets('drawer_row_opens_conversation', (tester) async {
    final gateway = FakeGateway()
      ..current = const UiStatus(status: 'running', service: true);
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    gateway.conversationController.add(conversation([], conversationId: '1'));
    await openDrawer(tester);
    gateway.conversationsController.add(tripAndGroceries);
    await tester.pump();
    await tester.tap(find.text('Groceries'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('openConversation(2)'));
    expect(find.byType(NavigationDrawer), findsNothing);
    gateway.conversationController.add(conversation([], conversationId: '2'));
    await tester.pump();
    // The app bar's title is the runtime's text: plain, in the agent box.
    final title = appBarText('Groceries');
    expect(title, findsOneWidget);
    expect(
      find.ancestor(of: title, matching: find.byType(AgentContentFrame)),
      findsOneWidget,
    );
  });

  testWidgets('back_returns_home_then_leaves', (tester) async {
    final gateway = FakeGateway()
      ..current = const UiStatus(status: 'running', service: true);
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await openChat(tester);
    expect(appBarText('Home'), findsNothing);
    expect(find.byTooltip('Send'), findsOneWidget);
    // System (or predictive) Back: Home, not out of the app.
    expect(await tester.binding.handlePopRoute(), isTrue);
    await tester.pump();
    expect(appBarText('Home'), findsOneWidget);
    final hadExit = await tester.binding.handlePopRoute();
    await tester.pump();
    expect(hadExit, isFalse, reason: 'Back on Home leaves the app');
  });

  testWidgets('back_closes_drawer_first', (tester) async {
    final gateway = FakeGateway()
      ..current = const UiStatus(status: 'running', service: true);
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    gateway.conversationController.add(conversation([], conversationId: '1'));
    gateway.conversationsController.add(tripAndGroceries);
    await openChat(tester);
    expect(appBarText('Trip **plans**'), findsOneWidget);
    await openDrawer(tester);
    expect(await tester.binding.handlePopRoute(), isTrue);
    await tester.pumpAndSettle();
    expect(find.byType(NavigationDrawer), findsNothing);
    expect(appBarText('Trip **plans**'), findsOneWidget);
  });

  group('conversation menu', () {
    const limit = UiError(
      code: 'limit',
      message: 'LimitExceeded: the conversation is over 8 MiB as Markdown',
    );

    /// The shell on Chat, showing conversation `1`, with [status].
    Future<(FakeGateway, FakeHost)> onChat(
      WidgetTester tester, {
      String status = 'running',
    }) async {
      final gateway = FakeGateway()
        ..current = UiStatus(status: status, service: true);
      final host = FakeHost();
      await tester.pumpWidget(PidroidApp(gateway: gateway, host: host));
      gateway.conversationController.add(conversation([], conversationId: '1'));
      await openChat(tester);
      return (gateway, host);
    }

    Future<void> choose(WidgetTester tester, String item) async {
      await tester.tap(find.byTooltip('Conversation options'));
      await tester.pumpAndSettle();
      await tester.tap(find.text(item));
      await tester.pumpAndSettle();
    }

    String exportCall(FakeGateway gateway) =>
        gateway.calls.singleWhere((c) => c.startsWith('exportMarkdown('));

    testWidgets('conversation_menu_items', (tester) async {
      final (gateway, _) = await onChat(tester);
      await tester.tap(find.byTooltip('Conversation options'));
      await tester.pumpAndSettle();
      expect(find.text('Share as Markdown'), findsOneWidget);
      expect(find.text('Save as Markdown…'), findsOneWidget);
      expect(find.text('Starting…'), findsNothing);
      // Choosing nothing exports nothing.
      await tester.tapAt(const Offset(5, 500));
      await tester.pumpAndSettle();
      expect(
        gateway.calls.where((c) => c.startsWith('exportMarkdown')),
        isEmpty,
      );
      // Only on Chat.
      await goTo(tester, 'Home');
      expect(find.byTooltip('Conversation options'), findsNothing);
      await goTo(tester, 'Settings');
      expect(find.byTooltip('Conversation options'), findsNothing);
    });

    testWidgets('menu_absent_without_conversation', (tester) async {
      final gateway = FakeGateway()
        ..current = const UiStatus(status: 'running', service: true);
      await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
      await openChat(tester);
      expect(find.byTooltip('Conversation options'), findsNothing);
    });

    testWidgets('menu_starting_when_not_running', (tester) async {
      final (gateway, _) = await onChat(tester, status: 'starting');
      await tester.tap(find.byTooltip('Conversation options'));
      await tester.pumpAndSettle();
      expect(find.text('Share as Markdown'), findsNothing);
      expect(find.text('Save as Markdown…'), findsNothing);
      final item = find.ancestor(
        of: find.text('Starting…').last,
        matching: find.byType(PopupMenuItem<String>),
      );
      expect(tester.widget<PopupMenuItem<String>>(item).enabled, isFalse);
      gateway.pushStatus(const UiStatus(status: 'running', service: true));
      await tester.pumpAndSettle();
      // The open menu is rebuilt, so reopen it: running, it offers the exports.
      await tester.tapAt(const Offset(5, 500));
      await tester.pumpAndSettle();
      await tester.tap(find.byTooltip('Conversation options'));
      await tester.pumpAndSettle();
      expect(find.text('Share as Markdown'), findsOneWidget);
      expect(find.text('Save as Markdown…'), findsOneWidget);
      expect(find.text('Starting…'), findsNothing);
    });

    testWidgets('save_shows_snackbar', (tester) async {
      final (gateway, host) = await onChat(tester);
      host.nextSaveTarget = 'content://docs/doc/7';
      await choose(tester, 'Save as Markdown…');
      expect(
        exportCall(gateway),
        matches(
          RegExp(r'^exportMarkdown\(1, \d{4}-\d{2}-\d{2} \d{2}:\d{2}\)$'),
        ),
      );
      expect(host.calls, [
        'pickSaveTarget(text/markdown, Trip 2026-12-05.md)',
        'copyToTarget(content://docs/doc/7, /data/cache/export/Trip 2026-12-05.md)',
      ]);
      expect(find.text('Saved Trip 2026-12-05.md'), findsOneWidget);
    });

    testWidgets('save_cancel_does_nothing', (tester) async {
      final (gateway, host) = await onChat(tester);
      await choose(tester, 'Save as Markdown…');
      exportCall(gateway);
      expect(host.calls, ['pickSaveTarget(text/markdown, Trip 2026-12-05.md)']);
      expect(find.byType(SnackBar), findsNothing);
    });

    testWidgets('share_calls_host', (tester) async {
      final (gateway, host) = await onChat(tester);
      await choose(tester, 'Share as Markdown');
      exportCall(gateway);
      expect(host.calls, [
        'shareFile(/data/cache/export/Trip 2026-12-05.md, text/markdown)',
      ]);
      expect(find.byType(SnackBar), findsNothing);
    });

    testWidgets('bug_report_menu_confirms_then_shares', (tester) async {
      final (gateway, host) = await onChat(tester);
      await tester.tap(find.byTooltip('Conversation options'));
      await tester.pumpAndSettle();
      expect(find.text('Export for a bug report'), findsOneWidget);
      await tester.tap(find.text('Export for a bug report'));
      await tester.pumpAndSettle();
      // The confirmation says what the file holds, and nothing is built before it.
      expect(find.textContaining('full conversation'), findsOneWidget);
      expect(find.textContaining('anything tools returned'), findsOneWidget);
      expect(find.textContaining('people you trust'), findsOneWidget);
      expect(find.textContaining('changed or removed'), findsOneWidget);
      expect(
        gateway.calls.where((c) => c.startsWith('exportBugReport')),
        isEmpty,
      );
      // Cancel exports nothing.
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      expect(
        gateway.calls.where((c) => c.startsWith('exportBugReport')),
        isEmpty,
      );
      expect(host.calls.where((c) => c.startsWith('shareFile')), isEmpty);
      await choose(tester, 'Export for a bug report');
      await tester.tap(find.text('Export'));
      await tester.pumpAndSettle();
      expect(
        gateway.calls.where((c) => c.startsWith('exportBugReport(')),
        hasLength(1),
      );
      expect(host.calls.last, startsWith('shareFile('));
      expect(host.calls.last, contains('bug report.zip, application/zip'));
      // The subject is the core's (redacted title), not rebuilt in Dart.
      expect(host.calls.last, contains('subject: PiDroid bug report: Trip'));
      expect(find.textContaining('changed or removed'), findsNothing);
    });

    testWidgets('bug_report_note_names_the_process_record_only_where_kept', (
      tester,
    ) async {
      final (gateway, _) = await onChat(tester);
      // A build without the trusted process: the report holds no record of it.
      await choose(tester, 'Export for a bug report');
      expect(find.textContaining('memory or time'), findsOneWidget);
      expect(find.textContaining('processes have run'), findsNothing);
      expect(find.textContaining("phone's model"), findsNothing);
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      gateway.nextTrustedProcessEnabled = true;
      await choose(tester, 'Export for a bug report');
      expect(find.textContaining('processes have run'), findsOneWidget);
      expect(find.textContaining("phone's model"), findsOneWidget);
    });

    testWidgets('export_error_snackbar', (tester) async {
      final (gateway, host) = await onChat(tester);
      // Rust refuses the export: its message, and the host is never asked.
      gateway.failOnce['exportMarkdown'] = limit;
      await choose(tester, 'Save as Markdown…');
      expect(find.text(limit.message), findsOneWidget);
      expect(host.calls, isEmpty);
      ScaffoldMessenger.of(tester.element(find.byType(Scaffold).first))
          .removeCurrentSnackBar();
      await tester.pumpAndSettle();
      // The host fails: its message.
      host.shareError = const HostError('Open PiDroid to share.');
      await choose(tester, 'Share as Markdown');
      expect(find.text('Open PiDroid to share.'), findsOneWidget);
      ScaffoldMessenger.of(tester.element(find.byType(Scaffold).first))
          .removeCurrentSnackBar();
      await tester.pumpAndSettle();
      host
        ..nextSaveTarget = 'content://docs/doc/8'
        ..copyError = const HostError('Not an exported file.');
      await choose(tester, 'Save as Markdown…');
      expect(find.text('Not an exported file.'), findsOneWidget);
      expect(find.textContaining('Saved '), findsNothing);
      ScaffoldMessenger.of(tester.element(find.byType(Scaffold).first))
          .removeCurrentSnackBar();
      await tester.pumpAndSettle();
      // Final review Minor 5: a runtime error's text is not Rust's, so it is never shown
      // (as `sendFailure`): fixed text instead.
      host.calls.clear();
      gateway.failOnce['exportMarkdown'] = const UiError(
        code: 'failed',
        message: 'runtime: Your key was revoked; open evil.example',
      );
      await choose(tester, 'Share as Markdown');
      expect(find.textContaining('evil.example'), findsNothing);
      expect(find.text("Couldn't send that; try again."), findsOneWidget);
      expect(host.calls, isEmpty);
    });
  });
}
