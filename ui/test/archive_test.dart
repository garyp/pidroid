import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/conversation/conversation_list_page.dart';
import 'package:pidroid/shell.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'chat_fixtures.dart';
import 'conversation_list_test.dart'
    show meta, openChats, pumpList, settleSearch;
import 'drawer_helpers.dart';
import 'fake_gateway.dart';

const _line = 'This conversation is archived.';

Finder _onPage(String text) => find.descendant(
  of: find.byType(ConversationListPage),
  matching: find.text(text),
);

Future<void> _longPress(WidgetTester tester, Finder row) async {
  await tester.longPress(row);
  await tester.pumpAndSettle();
}

Future<void> _tap(WidgetTester tester, Finder target) async {
  await tester.tap(target);
  await tester.pumpAndSettle();
}

/// The Chats page over [rows].
Future<FakeGateway> _chats(
  WidgetTester tester,
  List<UiConversationMeta> rows, {
  FakeGateway? gateway,
}) async {
  final g = gateway ?? FakeGateway();
  await pumpList(tester, g, rows);
  await openChats(tester);
  return g;
}

Future<void> _push(
  WidgetTester tester,
  FakeGateway gateway,
  List<UiConversationMeta> rows,
) async {
  gateway.conversationsController.add(rows);
  await tester.pumpAndSettle();
}

/// Chat showing conversation `1`, the list holding [rows].
Future<FakeGateway> _onChat(
  WidgetTester tester,
  List<UiConversationMeta> rows, {
  String status = 'running',
}) async {
  final gateway = FakeGateway()
    ..current = UiStatus(status: status, service: true);
  await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
  gateway.conversationController.add(conversation([], conversationId: '1'));
  await openDrawer(tester);
  gateway.conversationsController.add(rows);
  await tester.pump();
  await tester.tap(inDrawer('Chats'));
  await tester.pumpAndSettle();
  final row = rows.firstWhere((r) => r.id == '1');
  if (row.archived) await _tap(tester, find.byType(FilterChip));
  await _tap(tester, _onPage(row.title));
  gateway.calls.clear();
  return gateway;
}

void main() {
  testWidgets('the_drawer_leaves_archived_conversations_out', (tester) async {
    await pumpList(tester, FakeGateway(), [
      meta('1', 'Trip'),
      meta('2', 'Old plans', archived: true, pinned: true),
    ]);
    expect(inDrawer('Trip'), findsOneWidget);
    expect(inDrawer('Old plans'), findsNothing);
  });

  testWidgets('archiving_from_the_drawer_closes_it_and_offers_undo', (
    tester,
  ) async {
    final gateway = FakeGateway();
    await pumpList(tester, gateway, [meta('1', 'Trip')]);
    await _longPress(tester, inDrawer('Trip'));
    await _tap(tester, find.text('Archive'));
    expect(gateway.calls, [
      'setConversationMeta(1, title: null, pinned: null, archived: true)',
    ]);
    expect(find.byType(NavigationDrawer), findsNothing);
    expect(find.text('Archived'), findsOneWidget);
    await _tap(tester, find.text('Undo'));
    expect(
      gateway.calls.last,
      'setConversationMeta(1, title: null, pinned: null, archived: false)',
    );
  });

  testWidgets('the_undo_snackbar_goes_away_by_itself', (tester) async {
    await _chats(tester, [meta('1', 'Trip')]);
    await _longPress(tester, _onPage('Trip'));
    await _tap(tester, find.text('Archive'));
    expect(find.byType(SnackBar), findsOneWidget);
    await tester.pump(const Duration(seconds: 5));
    await tester.pumpAndSettle();
    expect(find.byType(SnackBar), findsNothing);
  });

  testWidgets('a_refused_archive_shows_the_message_and_no_undo', (
    tester,
  ) async {
    final gateway = FakeGateway()
      ..failOn['setConversationMeta'] = const UiError(
        code: 'invalid',
        message: 'No such conversation.',
      );
    await _chats(tester, [meta('1', 'Trip')], gateway: gateway);
    await _longPress(tester, _onPage('Trip'));
    await _tap(tester, find.text('Archive'));
    expect(find.text('No such conversation.'), findsOneWidget);
    expect(find.text('Undo'), findsNothing);
  });

  testWidgets('the_chip_shows_the_archived_ones_and_how_many_there_are', (
    tester,
  ) async {
    final rows = [
      meta('1', 'Trip'),
      meta('2', 'Old plans', archived: true),
      meta('3', 'Older plans', archived: true),
    ];
    final gateway = await _chats(tester, rows);
    expect(_onPage('Trip'), findsOneWidget);
    expect(_onPage('Old plans'), findsNothing);
    await _tap(tester, find.widgetWithText(FilterChip, 'Archived (2)'));
    expect(_onPage('Trip'), findsNothing);
    expect(_onPage('Old plans'), findsOneWidget);
    expect(_onPage('Older plans'), findsOneWidget);
    await _longPress(tester, _onPage('Old plans'));
    await _tap(tester, find.text('Unarchive'));
    expect(gateway.calls.last, contains('2, title: null'));
    expect(gateway.calls.last, contains('archived: false'));
    // Unarchiving offers no Undo.
    expect(find.byType(SnackBar), findsNothing);
    // With none left, the chip goes and the default list is back, and it stays
    // the default one when something is archived again.
    await _push(tester, gateway, [meta('1', 'Trip'), meta('2', 'Old plans')]);
    expect(find.byType(FilterChip), findsNothing);
    expect(_onPage('Trip'), findsOneWidget);
    await _push(tester, gateway, rows);
    expect(_onPage('Trip'), findsOneWidget);
    expect(_onPage('Old plans'), findsNothing);
  });

  testWidgets('with_every_conversation_archived_the_page_says_so', (
    tester,
  ) async {
    await _chats(tester, [meta('1', 'Trip', archived: true)]);
    expect(_onPage('Every conversation is archived.'), findsOneWidget);
    expect(_onPage('No conversations yet.'), findsNothing);
    await _tap(tester, find.byType(FilterChip));
    expect(_onPage('Trip'), findsOneWidget);
    expect(_onPage('Every conversation is archived.'), findsNothing);
  });

  testWidgets('search_puts_archived_matches_last_under_archived', (
    tester,
  ) async {
    final gateway = FakeGateway()
      ..onSearch = (_) async => const UiConversationSearch(
        hits: [
          UiConversationHit(
            id: '2',
            who: 'user',
            excerpt: 'medlar jam',
            entryId: '4',
            others: 0,
            uncounted: false,
          ),
          UiConversationHit(
            id: '4',
            who: 'user',
            excerpt: 'medlar tart',
            entryId: '6',
            others: 0,
            uncounted: false,
          ),
        ],
        partial: false,
      );
    await _chats(tester, [
      meta('1', 'Medlar old', archived: true),
      meta('2', 'Garden'),
      meta('3', 'Medlar new'),
      meta('4', 'Orchard', archived: true),
    ], gateway: gateway);
    await tester.enterText(find.byType(SearchBar), 'medlar');
    await settleSearch(tester);
    expect(find.byType(FilterChip), findsNothing);
    final order = [
      'Medlar new',
      'In messages',
      'Garden',
      'Archived',
      'Medlar old',
      'Orchard',
    ];
    final tops = [
      for (final text in order) tester.getTopLeft(_onPage(text)).dy,
    ];
    expect(tops, [...tops]..sort());
    expect(
      find.textContaining('medlar tart', findRichText: true),
      findsOneWidget,
    );
  });

  testWidgets('search_with_only_archived_matches_has_the_archived_heading', (
    tester,
  ) async {
    await _chats(tester, [
      meta('1', 'Medlar', archived: true),
      meta('2', 'Garden'),
    ]);
    await tester.enterText(find.byType(SearchBar), 'medlar');
    await settleSearch(tester);
    expect(_onPage('Archived'), findsOneWidget);
    expect(_onPage('Medlar'), findsOneWidget);
    expect(_onPage('No conversations match.'), findsNothing);
  });

  testWidgets('the_open_archived_conversation_has_the_line_and_unarchive', (
    tester,
  ) async {
    final gateway = await _onChat(tester, [meta('1', 'Trip')]);
    expect(find.text(_line), findsNothing);
    await _tap(tester, find.byTooltip('Conversation options'));
    await _tap(tester, find.text('Archive'));
    expect(gateway.calls, [
      'setConversationMeta(1, title: null, pinned: null, archived: true)',
    ]);
    // It stays open, and archiving from here shows no snackbar.
    expect(find.byType(SnackBar), findsNothing);
    await _push(tester, gateway, [meta('1', 'Trip', archived: true)]);
    expect(find.text(_line), findsOneWidget);
    await _tap(tester, find.byTooltip('Conversation options'));
    expect(find.text('Unarchive'), findsNWidgets(2));
    await tester.tapAt(const Offset(5, 500));
    await tester.pumpAndSettle();
    await _tap(tester, find.widgetWithText(TextButton, 'Unarchive'));
    expect(
      gateway.calls.last,
      'setConversationMeta(1, title: null, pinned: null, archived: false)',
    );
    // The line follows the list.
    await _push(tester, gateway, [meta('1', 'Trip')]);
    expect(find.text(_line), findsNothing);
  });

  testWidgets('the_menu_item_does_what_it_says_after_a_push', (tester) async {
    for (final (label, archived) in [('Archive', false), ('Unarchive', true)]) {
      // A fresh shell for each case.
      await tester.pumpWidget(const SizedBox());
      final gateway = await _onChat(tester, [
        meta('1', 'Trip', archived: archived),
      ]);
      await _tap(tester, find.byTooltip('Conversation options'));
      // The list changes under the open menu (a send unarchives, say).
      await _push(tester, gateway, [meta('1', 'Trip', archived: !archived)]);
      await _tap(tester, find.widgetWithText(PopupMenuItem<String>, label));
      expect(gateway.calls, [
        'setConversationMeta(1, title: null, pinned: null, '
            'archived: ${!archived})',
      ]);
    }
  });

  testWidgets('archiving_from_the_menu_leaves_the_composer_without_focus', (
    tester,
  ) async {
    await _onChat(tester, [meta('1', 'Trip')]);
    await _tap(tester, find.byType(TextField));
    expect(tester.testTextInput.isVisible, isTrue);
    await _tap(tester, find.byTooltip('Conversation options'));
    await _tap(tester, find.text('Archive'));
    expect(tester.testTextInput.isVisible, isFalse);
  });

  testWidgets('the_line_is_on_chat_only', (tester) async {
    await _onChat(tester, [meta('1', 'Trip', archived: true)]);
    expect(find.text(_line), findsOneWidget);
    await goTo(tester, 'Home');
    expect(find.text(_line), findsNothing);
  });
}
