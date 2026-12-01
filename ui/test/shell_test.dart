// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/shell.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'chat_fixtures.dart';
import 'fake_gateway.dart';

Future<void> openChat(WidgetTester tester) async {
  await tester.tap(find.text('Chat'));
  await tester.pump();
}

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

  testWidgets('inbox_badge_counts_approvals', (tester) async {
    final gateway = FakeGateway();
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    gateway.inboxController.add(
      UiInbox(
        approvals: [
          for (final id in ['a1', 'a2'])
            UiApproval(
              id: id,
              taskId: 't',
              tool: 'write',
              capability: 'fs:/files:write',
              fields: const [],
              description: 'd',
              createdMs: 0,
              onceAllowed: true,
              siteAllowed: false,
            ),
        ],
        notices: const [],
        extensions: const [],
      ),
    );
    await tester.pump();
    expect(find.text('2'), findsOneWidget);
  });

  testWidgets('settings_has_no_composer', (tester) async {
    await tester.pumpWidget(
      PidroidApp(gateway: FakeGateway(), host: FakeHost()),
    );
    expect(find.byTooltip('Send'), findsOneWidget);
    await tester.tap(find.text('Settings'));
    await tester.pump();
    expect(find.byTooltip('Send'), findsNothing);
  });

  testWidgets('inbox_route_selects_inbox', (tester) async {
    final host = FakeHost()..pendingRoute = 'inbox';
    await tester.pumpWidget(PidroidApp(gateway: FakeGateway(), host: host));
    await tester.pump();
    final bar = tester.widget<NavigationBar>(find.byType(NavigationBar));
    expect(bar.selectedIndex, 1);
    expect(host.pendingRoute, isNull);
  });

  testWidgets('chat_route_opens_conversation', (tester) async {
    final host = FakeHost()..pendingRoute = 'chat:c1';
    final gateway = FakeGateway();
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: host));
    await tester.pump();
    final bar = tester.widget<NavigationBar>(find.byType(NavigationBar));
    expect(bar.selectedIndex, 2);
    expect(host.pendingRoute, isNull);
    expect(gateway.calls, contains('openConversation(c1)'));
    // Chat shows the conversation, not the list, even when the list was open.
    gateway.pushStatus(const UiStatus(status: 'running', service: true));
    await tester.pump();
    expect(find.byType(BackButton), findsOneWidget);
    await tester.tap(find.byType(BackButton));
    await tester.pump();
    expect(find.text('New conversation'), findsOneWidget);
    host.routeController.add('chat:c1');
    await tester.pump();
    expect(find.byType(BackButton), findsOneWidget);
    // A refused id (not listed) changes nothing else.
    gateway.failOn['openConversation'] = const UiError(
      code: 'invalid',
      message: 'no such conversation',
    );
    host.routeController.add('chat:999');
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('openConversation(999)'));
    expect(
      tester.widget<NavigationBar>(find.byType(NavigationBar)).selectedIndex,
      2,
    );
    // A route that is not a conversation id changes nothing.
    await tester.tap(find.text('Settings'));
    await tester.pump();
    host.routeController.add('chat:../x');
    await tester.pumpAndSettle();
    expect(
      tester.widget<NavigationBar>(find.byType(NavigationBar)).selectedIndex,
      3,
    );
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
    await tester.tap(find.text('Settings'));
    await tester.pump();
    await tester.tap(find.text('Provider key'));
    await tester.pumpAndSettle();
    expect(find.byType(NavigationBar), findsNothing);
    host.routeController.add('inbox');
    await tester.pumpAndSettle();
    final bar = tester.widget<NavigationBar>(find.byType(NavigationBar));
    expect(bar.selectedIndex, 1);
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

  testWidgets('chat_list_and_back', (tester) async {
    final gateway = FakeGateway()
      ..current = const UiStatus(status: 'running', service: true);
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await openChat(tester);
    gateway.conversationController.add(conversation([], conversationId: '1'));
    gateway.conversationsController.add([
      const UiConversationMeta(
        id: '1',
        title: 'Trip **plans**',
        createdMs: 0,
        updatedMs: 0,
        pinned: false,
      ),
      const UiConversationMeta(
        id: '2',
        title: 'Groceries',
        createdMs: 0,
        updatedMs: 0,
        pinned: false,
      ),
    ]);
    await tester.pump();
    // The app bar's title is the runtime's text: plain, in the agent box.
    final title = find.text('Trip **plans**');
    expect(title, findsOneWidget);
    expect(
      find.ancestor(of: title, matching: find.byType(AgentContentFrame)),
      findsOneWidget,
    );
    await tester.tap(find.byType(BackButton));
    await tester.pump();
    gateway.conversationsController.add([
      const UiConversationMeta(
        id: '2',
        title: 'Groceries',
        createdMs: 0,
        updatedMs: 0,
        pinned: false,
      ),
    ]);
    await tester.pump();
    await tester.tap(find.text('Groceries'));
    await tester.pump();
    expect(gateway.calls, contains('openConversation(2)'));
    expect(find.byType(BackButton), findsOneWidget);
  });

  testWidgets('back_in_conversation_returns_to_list', (tester) async {
    final gateway = FakeGateway()
      ..current = const UiStatus(status: 'running', service: true);
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await openChat(tester);
    expect(find.byType(BackButton), findsOneWidget);
    expect(find.byTooltip('Send'), findsOneWidget);
    // System (or predictive) Back: the list, not out of the app.
    expect(await tester.binding.handlePopRoute(), isTrue);
    await tester.pump();
    expect(find.text('New conversation'), findsOneWidget);
    // No composer on the list: sending is from an open conversation.
    expect(find.byTooltip('Send'), findsNothing);
    final hadExit = await tester.binding.handlePopRoute();
    await tester.pump();
    expect(hadExit, isFalse, reason: 'Back on the list leaves the app');
  });
}
