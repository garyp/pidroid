// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/agent_frame.dart';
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
  ),
  UiConversationMeta(
    id: '2',
    title: 'Groceries',
    createdMs: 0,
    updatedMs: 0,
    pinned: false,
  ),
];

UiInbox twoApprovals() => UiInbox(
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
        siteAllowed: false,
        localNetwork: false,
      ),
  ],
  notices: const [],
  extensions: const [],
  skills: const [],
);

void main() {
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
    gateway.pushStatus(const UiStatus(status: 'missing_key', service: false));
    await tester.pump();
    expect(find.text('PiDroid: missing_key'), findsOneWidget);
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
      'Chat',
      'Settings',
      'New conversation',
    ]) {
      expect(
        find.descendant(of: drawer, matching: find.text(label)),
        findsOneWidget,
      );
    }
    expect(
      find.descendant(of: drawer, matching: find.byType(SearchBar)),
      findsOneWidget,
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

  testWidgets('settings_has_no_composer', (tester) async {
    await tester.pumpWidget(
      PidroidApp(gateway: FakeGateway(), host: FakeHost()),
    );
    expect(find.byTooltip('Send'), findsOneWidget);
    await goTo(tester, 'Settings');
    expect(appBarText('Settings'), findsOneWidget);
    expect(find.byTooltip('Send'), findsNothing);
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
    await tester.tap(find.text('Provider key'));
    await tester.pumpAndSettle();
    expect(find.text('Provider API key'), findsWidgets);
    host.routeController.add('inbox');
    await tester.pumpAndSettle();
    expect(appBarText('Inbox'), findsOneWidget);
    expect(find.text('Provider API key'), findsNothing);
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
}
