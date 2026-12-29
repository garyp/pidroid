import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/host.dart' show StagedFile;
import 'package:pidroid/conversation/conversation_list_page.dart';
import 'package:pidroid/conversation/conversation_page.dart' show jumpFailed;
import 'package:pidroid/conversation/conversation_search.dart';
import 'package:pidroid/shell.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'chat_fixtures.dart';
import 'drawer_helpers.dart';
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
  waiting: false,
);

/// Pumps the app over [gateway], opens the drawer and pushes [rows] (the drawer's list).
Future<void> pumpList(
  WidgetTester tester,
  FakeGateway gateway,
  List<UiConversationMeta> rows, {
  FakeHost? host,
}) async {
  await tester.pumpWidget(
    PidroidApp(gateway: gateway, host: host ?? FakeHost()),
  );
  await openDrawer(tester);
  gateway.conversationsController.add(rows);
  await tester.pump();
  gateway.calls.clear();
}

/// The drawer closed and Chat is shown (the conversation opened).
void expectOnChat() {
  expect(find.byType(NavigationDrawer), findsNothing);
  expect(appBarText('Home'), findsNothing);
}

/// Past the pause after which a query searches message text.
Future<void> settleSearch(WidgetTester tester) async {
  await tester.pump(ConversationSearch.pause);
  await tester.pump();
}

/// The open drawer's Chats: the full-screen list.
Future<void> openChats(WidgetTester tester) async {
  await tester.tap(inDrawer('Chats'));
  await tester.pumpAndSettle();
}

void main() {
  testWidgets('a_full_list_says_so', (tester) async {
    final gateway = FakeGateway();
    await tester.pumpWidget(
      MaterialApp(
        home: ConversationListPage(
          gateway: gateway,
          conversations: ValueNotifier(const []),
          shownId: null,
        ),
      ),
    );
    expect(find.text(chatListFull), findsNothing);
    gateway.fullController.add(true);
    await tester.pumpAndSettle();
    expect(find.text(chatListFull), findsOneWidget);
  });

  testWidgets('list_shows_whole_titles_and_searches_them', (tester) async {
    final gateway = FakeGateway();
    const long =
        'Plan the long trip to Rome with every museum, train and restaurant';
    await pumpList(tester, gateway, [
      meta('1', long),
      meta('2', 'Groceries'),
      meta('3', 'rome notes', pinned: true),
    ]);
    await openChats(tester);
    final page = find.byType(ConversationListPage);
    Finder onPage(String t) =>
        find.descendant(of: page, matching: find.text(t));
    expect(tester.widget<Text>(onPage(long)).maxLines, isNull);
    // Pinned first, as in the drawer.
    expect(
      tester.getTopLeft(onPage('rome notes')).dy,
      lessThan(tester.getTopLeft(onPage(long)).dy),
    );
    await tester.enterText(find.byType(SearchBar), 'ROME');
    await tester.pump();
    expect(onPage(long), findsOneWidget);
    expect(onPage('rome notes'), findsOneWidget);
    expect(onPage('Groceries'), findsNothing);
    await tester.enterText(find.byType(SearchBar), 'zzz');
    await settleSearch(tester);
    expect(onPage('No conversations match.'), findsOneWidget);
  });

  group('message text', () {
    const inMessages = UiConversationSearch(
      hits: [
        UiConversationHit(
          id: '2',
          who: 'assistant',
          excerpt: 'The Medlar is ripe',
          entryId: '5',
        ),
        UiConversationHit(
          id: '1',
          who: 'user',
          excerpt: 'medlar again',
          entryId: '9',
        ),
      ],
      partial: false,
    );

    Future<FakeGateway> searching(
      WidgetTester tester, {
      Future<UiConversationSearch> Function(String)? answer,
    }) async {
      final gateway = FakeGateway();
      if (answer != null) gateway.onSearch = answer;
      await pumpList(tester, gateway, [
        meta('1', 'Medlar jam'),
        meta('2', 'Garden'),
      ]);
      await openChats(tester);
      return gateway;
    }

    Finder onPage(String t) => find.descendant(
      of: find.byType(ConversationListPage),
      matching: find.textContaining(t),
    );
    double top(WidgetTester tester, String t) =>
        tester.getTopLeft(onPage(t).first).dy;

    testWidgets('comes_after_titles_with_the_words_in_bold', (tester) async {
      await searching(tester, answer: (_) async => inMessages);
      await tester.enterText(find.byType(SearchBar), 'medlar');
      await settleSearch(tester);
      expect(top(tester, 'In titles'), lessThan(top(tester, 'Medlar jam')));
      expect(top(tester, 'Medlar jam'), lessThan(top(tester, 'In messages')));
      expect(top(tester, 'In messages'), lessThan(top(tester, 'Garden')));
      // Matching by title and text: once, without an excerpt.
      expect(onPage('Medlar jam'), findsOneWidget);
      expect(onPage('medlar again'), findsNothing);
      final excerpt = tester.widget<Text>(
        onPage('Assistant: The Medlar is ripe'),
      );
      final bold = [
        for (final s in (excerpt.textSpan! as TextSpan).children!)
          if ((s as TextSpan).style?.fontWeight == FontWeight.bold) s.text,
      ];
      expect(bold, ['Medlar']);
      expect(excerpt.maxLines, 2);
      // Under its title, above the time.
      expect(
        top(tester, 'Assistant: The Medlar is ripe'),
        lessThan(tester.getTopLeft(onPage('1970').last).dy),
      );
    });

    for (final found in [true, false]) {
      testWidgets('a_hit_in_the_text_opens_at_the_match_$found', (
        tester,
      ) async {
        final gateway = await searching(
          tester,
          answer: (_) async => inMessages,
        );
        gateway.nextShowEntry = found;
        await tester.enterText(find.byType(SearchBar), 'medlar');
        await settleSearch(tester);
        await tester.tap(onPage('Garden'));
        await tester.pumpAndSettle();
        expect(
          gateway.calls.where(
            (c) => c.startsWith('openConversation') || c.startsWith('show'),
          ),
          ['openConversation(2)', 'showEntry(2, 5)'],
        );
        expect(find.text(jumpFailed), found ? findsNothing : findsOneWidget);
      });
    }

    testWidgets('a_hit_in_the_title_opens_as_usual', (tester) async {
      final gateway = await searching(tester, answer: (_) async => inMessages);
      await tester.enterText(find.byType(SearchBar), 'medlar');
      await settleSearch(tester);
      await tester.tap(onPage('Medlar jam'));
      await tester.pumpAndSettle();
      expect(gateway.calls, contains('openConversation(1)'));
      expect(gateway.calls.where((c) => c.startsWith('showEntry')), isEmpty);
    });

    testWidgets('titles_alone_have_no_heading', (tester) async {
      await searching(tester);
      await tester.enterText(find.byType(SearchBar), 'jam medlar');
      await settleSearch(tester);
      expect(onPage('Medlar jam'), findsOneWidget);
      expect(onPage('In titles'), findsNothing);
      expect(onPage('In messages'), findsNothing);
    });

    testWidgets('says_it_is_searching_until_it_has_the_answer', (tester) async {
      final answer = Completer<UiConversationSearch>();
      await searching(tester, answer: (_) => answer.future);
      await tester.enterText(find.byType(SearchBar), 'zzz');
      await settleSearch(tester);
      expect(onPage('Searching messages…'), findsOneWidget);
      expect(onPage('No conversations match.'), findsNothing);
      answer.complete(const UiConversationSearch(hits: [], partial: true));
      await tester.pump();
      expect(onPage('Searching messages…'), findsNothing);
      expect(onPage('No conversations match.'), findsOneWidget);
      expect(onPage('Only part of your history was searched.'), findsOneWidget);
    });

    testWidgets('keeps_title_results_when_it_fails', (tester) async {
      await searching(tester, answer: (_) async => throw StateError('gone'));
      await tester.enterText(find.byType(SearchBar), 'jam');
      await settleSearch(tester);
      expect(onPage('Medlar jam'), findsOneWidget);
      expect(onPage("Couldn't search message text."), findsOneWidget);
    });

    testWidgets('ignores_a_late_answer_to_an_older_query', (tester) async {
      final older = Completer<UiConversationSearch>();
      await searching(
        tester,
        answer: (q) => q == 'medlar'
            ? older.future
            : Future.value(
                const UiConversationSearch(hits: [], partial: false),
              ),
      );
      await tester.enterText(find.byType(SearchBar), 'medlar');
      await settleSearch(tester);
      await tester.enterText(find.byType(SearchBar), 'quince');
      await settleSearch(tester);
      older.complete(inMessages);
      await tester.pump();
      expect(onPage('Garden'), findsNothing);
      expect(onPage('No conversations match.'), findsOneWidget);
    });

    testWidgets('waits_for_two_characters_and_a_pause', (tester) async {
      final gateway = await searching(tester);
      await tester.enterText(find.byType(SearchBar), 'm');
      await settleSearch(tester);
      await tester.enterText(find.byType(SearchBar), 'me');
      await tester.pump(const Duration(milliseconds: 100));
      await tester.enterText(find.byType(SearchBar), 'med ');
      await settleSearch(tester);
      expect(gateway.calls, ['searchConversations(med)']);
    });
  });

  testWidgets('list_opens_the_tapped_conversation', (tester) async {
    final gateway = FakeGateway();
    await pumpList(tester, gateway, [meta('1', 'Trip'), meta('2', 'Food')]);
    await openChats(tester);
    await tester.tap(
      find.descendant(
        of: find.byType(ConversationListPage),
        matching: find.text('Food'),
      ),
    );
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('openConversation(2)'));
    expect(find.byType(ConversationListPage), findsNothing);
    expectOnChat();
  });

  testWidgets('back_from_the_list_returns_to_where_the_user_was', (
    tester,
  ) async {
    final gateway = FakeGateway();
    await pumpList(tester, gateway, [meta('1', 'Trip')]);
    await openChats(tester);
    // A later push to the list shows on the open page.
    gateway.conversationsController.add([meta('1', 'Trip'), meta('2', 'Food')]);
    await tester.pumpAndSettle();
    expect(find.text('Food'), findsOneWidget);
    await tester.pageBack();
    await tester.pumpAndSettle();
    expect(find.byType(ConversationListPage), findsNothing);
    expect(appBarText('Home'), findsOneWidget);
    expect(gateway.calls, isEmpty);
  });

  testWidgets('list_starts_a_new_conversation', (tester) async {
    final gateway = FakeGateway();
    await pumpList(tester, gateway, [meta('1', 'Trip')]);
    await openChats(tester);
    await tester.tap(find.text('New conversation'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains(startsWith('newConversation')));
    expectOnChat();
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
    await pumpList(tester, gateway, [meta('7', 'Trip')]);
    await tester.tap(find.text('Trip'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['openConversation(7)']);
    expectOnChat();
  });

  testWidgets('new_conversation_opens_it', (tester) async {
    final gateway = FakeGateway()..nextConversationId = '9';
    await pumpList(tester, gateway, [meta('1', 'Trip')]);
    await tester.tap(inDrawer('New conversation'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['newConversation']);
    expectOnChat();
  });

  // Task 5 carry-over: the stored default model is gone (an update dropped it). The button
  // opens the required picker (model_picker_test.dart); dismissed, the reason stays in the
  // snackbar, never silently; Settings stays reachable from the drawer.
  testWidgets('new_conversation_model_unavailable_shows_reason', (
    tester,
  ) async {
    const reason = 'The default model is no longer available; choose another';
    // With a model to choose, the picker says why one is needed.
    final gateway = FakeGateway()
      ..modelsResult = const [
        UiModel(
          provider: 'anthropic',
          providerName: 'Anthropic',
          id: 'm',
          name: 'M',
          contextWindow: 1000,
          thinkingLevels: ['off'],
          images: false,
        ),
      ]
      ..failOn['newConversation'] = const UiError(
        code: 'model_unavailable',
        message: reason,
      );
    await pumpList(tester, gateway, const []);
    await tester.tap(inDrawer('New conversation'));
    await tester.pumpAndSettle();
    expect(find.text(reason), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['newConversation', 'models']);
    expect(find.byType(NavigationDrawer), findsNothing);
    expect(find.text(reason), findsOneWidget);
    expect(appBarText('Home'), findsOneWidget);
    await goTo(tester, 'Settings');
    expect(appBarText('Settings'), findsOneWidget);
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
    // The drawer stays open on its list.
    expect(find.byType(NavigationDrawer), findsOneWidget);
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

  // Task 0 review: the shell hears of a request before Rust is asked: the files staged for
  // the conversation shown go at once.
  testWidgets('request_before_open', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost()
      ..nextAttachments = [
        StagedFile(name: 'a.txt', path: '/stage/att1', mime: 'text/plain'),
      ];
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: host));
    gateway.conversationController.add(conversation([], conversationId: '7'));
    await tester.tap(find.byTooltip('Attach'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Files'));
    await tester.pumpAndSettle();
    expect(find.byType(InputChip), findsOneWidget);
    await openDrawer(tester);
    gateway.conversationsController.add([meta('3', 'Trip')]);
    await tester.pump();
    gateway.hold = Completer<void>();
    await tester.tap(find.text('Trip'));
    await tester.pump();
    expect(gateway.calls.last, 'openConversation(3)');
    // Send is off until Rust shows the conversation asked for.
    final send = find.byWidgetPredicate(
      (w) => w is IconButton && w.tooltip == 'Send',
    );
    expect(tester.widget<IconButton>(send).onPressed, isNull);
    expect(
      find.byType(NavigationDrawer),
      findsOneWidget,
      reason: 'Rust has not answered yet',
    );
    await tester.tap(inDrawer('New conversation'));
    await tester.pump();
    expect(gateway.calls.last, 'newConversation');
    gateway.hold!.complete();
    await tester.pumpAndSettle();
    expectOnChat();
  });
}
