import 'dart:async';

// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/conversation/conversation_list_page.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'fake_gateway.dart';

UiConversationMeta meta(
  String id,
  String title, {
  bool pinned = false,
  int updatedMs = 0,
}) => UiConversationMeta(
  id: id,
  title: title,
  createdMs: 0,
  updatedMs: updatedMs,
  pinned: pinned,
);

/// Pumps the list over [gateway], pushes [rows], and records each `onOpen` id in [opened].
Future<void> pumpList(
  WidgetTester tester,
  FakeGateway gateway,
  List<UiConversationMeta> rows, {
  List<String>? opened,
  List<String?>? requested,
}) async {
  await tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: ConversationListPage(
          gateway: gateway,
          onOpen: (id) => opened?.add(id),
          onRequest: (id) => requested?.add(id),
        ),
      ),
    ),
  );
  gateway.conversationsController.add(rows);
  await tester.pump();
}

void main() {
  testWidgets('search_filters', (tester) async {
    final gateway = FakeGateway();
    await pumpList(tester, gateway, [
      meta('1', 'Trip to Rome'),
      meta('2', 'Groceries'),
      meta('3', 'rome notes'),
    ]);
    expect(find.text('Groceries'), findsOneWidget);
    await tester.enterText(find.byType(SearchBar), 'ROME');
    await tester.pump();
    expect(find.text('Trip to Rome'), findsOneWidget);
    expect(find.text('rome notes'), findsOneWidget);
    expect(find.text('Groceries'), findsNothing);
  });

  testWidgets('titles_are_agent_text', (tester) async {
    final gateway = FakeGateway();
    await pumpList(tester, gateway, [meta('1', '# Not a heading')]);
    // Plain text in the agent box: never Markdown, never chrome.
    final title = find.text('# Not a heading');
    expect(title, findsOneWidget);
    expect(
      find.ancestor(of: title, matching: find.byType(AgentContentFrame)),
      findsOneWidget,
    );
    final text = tester.widget<Text>(title);
    expect(text.maxLines, 1);
  });

  testWidgets('tap_opens_conversation', (tester) async {
    final gateway = FakeGateway();
    final opened = <String>[];
    await pumpList(tester, gateway, [meta('7', 'Trip')], opened: opened);
    await tester.tap(find.text('Trip'));
    await tester.pump();
    expect(gateway.calls, ['openConversation(7)']);
    expect(opened, ['7']);
  });

  testWidgets('new_conversation_opens_it', (tester) async {
    final gateway = FakeGateway()..nextConversationId = '9';
    final opened = <String>[];
    await pumpList(tester, gateway, [meta('1', 'Trip')], opened: opened);
    await tester.tap(find.text('New conversation'));
    await tester.pump();
    expect(gateway.calls, ['newConversation']);
    expect(opened, ['9']);
  });

  testWidgets('rename_calls_meta', (tester) async {
    final gateway = FakeGateway();
    await pumpList(tester, gateway, [meta('1', 'Trip')]);
    await tester.longPress(find.text('Trip'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Rename'));
    await tester.pumpAndSettle();
    await tester.enterText(
      find.descendant(
        of: find.byType(AlertDialog),
        matching: find.byType(TextField),
      ),
      'Rome in May',
    );
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(gateway.calls, [
      'setConversationMeta(1, title: Rome in May, pinned: null)',
    ]);
  });

  testWidgets('rename_refusal_shows_message', (tester) async {
    final gateway = FakeGateway()
      ..failOn['setConversationMeta'] = const UiError(
        code: 'invalid',
        message: 'The title is over 200 bytes.',
      );
    await pumpList(tester, gateway, [meta('1', 'Trip')]);
    await tester.longPress(find.text('Trip'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Rename'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(find.text('The title is over 200 bytes.'), findsOneWidget);
  });

  testWidgets('pin_and_unpin', (tester) async {
    final gateway = FakeGateway();
    await pumpList(tester, gateway, [
      meta('1', 'Trip'),
      meta('2', 'Notes', pinned: true),
    ]);
    await tester.longPress(find.text('Trip'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Pin'));
    await tester.pumpAndSettle();
    await tester.longPress(find.text('Notes'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Unpin'));
    await tester.pumpAndSettle();
    expect(gateway.calls, [
      'setConversationMeta(1, title: null, pinned: true)',
      'setConversationMeta(2, title: null, pinned: false)',
    ]);
  });

  testWidgets('pinned_first', (tester) async {
    final gateway = FakeGateway();
    final now = DateTime.now().millisecondsSinceEpoch;
    await pumpList(tester, gateway, [
      meta('1', 'Recent', updatedMs: now),
      meta('2', 'Pinned', pinned: true, updatedMs: now - 3 * 3600 * 1000),
    ]);
    final pinned = tester.getTopLeft(find.text('Pinned')).dy;
    final recent = tester.getTopLeft(find.text('Recent')).dy;
    expect(pinned, lessThan(recent));
    expect(find.byIcon(Icons.push_pin), findsOneWidget);
    expect(find.text('3 h'), findsOneWidget);
    expect(find.text('now'), findsOneWidget);
  });

  // Task 0 review: the shell hears of a request before Rust is asked (its staged files go).
  testWidgets('request_before_open', (tester) async {
    final gateway = FakeGateway()..hold = Completer<void>();
    final requested = <String?>[];
    final opened = <String>[];
    await pumpList(
      tester,
      gateway,
      [meta('3', 'Trip')],
      opened: opened,
      requested: requested,
    );
    await tester.tap(find.text('Trip'));
    await tester.pump();
    expect(requested, ['3']);
    expect(opened, isEmpty, reason: 'Rust has not answered yet');
    await tester.tap(find.text('New conversation'));
    await tester.pump();
    expect(requested, ['3', null]);
    gateway.hold!.complete();
    await tester.pumpAndSettle();
    expect(opened, ['3', '2']);
  });
}
