// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/settings/grants_page.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'fake_gateway.dart';

/// A grant as Rust lists it: [conversation] set for a "This conversation" grant.
UiGrant grant(
  int id, {
  String verb = 'read',
  String path = '/fs/files/notes',
  String? sentence,
  String status = 'Allow · Always',
  String scope = 'always',
  String? conversation,
}) => UiGrant(
  id: id,
  verb: verb,
  path: path,
  matching: 'prefix',
  sentence: sentence ?? 'Grant $id',
  status: status,
  mode: 'allow',
  scope: scope,
  conversation: conversation,
  usesKeys: const [],
);

UiConversationMeta meta(String id, String title) => UiConversationMeta(
  id: id,
  title: title,
  createdMs: 0,
  updatedMs: 0,
  pinned: false,
  waiting: false,
);

/// Settings → Permissions over [gateway], then the conversation list [conversations] as the
/// runtime pushes it.
Future<void> pumpGrants(
  WidgetTester tester,
  FakeGateway gateway, [
  List<UiConversationMeta> conversations = const [],
]) async {
  tester.view.physicalSize = const Size(800, 1600);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    MaterialApp(
      home: GrantsPage(gateway: gateway, host: FakeHost()),
    ),
  );
  gateway.conversationsController.add(conversations);
  await tester.pumpAndSettle();
}

Finder inBlock(String thread, Finder f) =>
    find.descendant(of: find.byKey(ValueKey('thread-$thread')), matching: f);

double y(WidgetTester tester, Finder f) => tester.getTopLeft(f).dy;

void main() {
  // B9: "Everywhere" (Always and 1 hour), then one block per conversation thread.
  testWidgets('groups_everywhere_and_threads', (tester) async {
    final gateway = FakeGateway()
      ..nextGrants = [
        grant(1, sentence: 'Everywhere one'),
        grant(
          2,
          sentence: 'Trip one',
          status: 'Allow · This conversation',
          scope: 'conversation',
          conversation: '2',
        ),
        grant(
          3,
          sentence: 'Recipes one',
          status: 'Allow · This conversation',
          scope: 'conversation',
          conversation: '5',
        ),
        grant(
          4,
          sentence: 'Everywhere two',
          status: 'Allow · 1 hour · until 14:05',
          scope: '1h',
        ),
        grant(
          5,
          sentence: 'Trip two',
          status: 'Deny · This conversation',
          scope: 'conversation',
          conversation: '2',
        ),
      ];
    await pumpGrants(tester, gateway, [
      meta('5', 'Recipes'),
      meta('2', 'Trip planning'),
    ]);
    expect(find.text('Everywhere'), findsOneWidget);
    expect(find.text('In “Trip planning”'), findsOneWidget);
    expect(find.text('In “Recipes”'), findsOneWidget);
    // Each thread's grants are in its block, under its title and root id.
    for (final (thread, title, sentences) in [
      ('2', 'In “Trip planning”', ['Trip one', 'Trip two']),
      ('5', 'In “Recipes”', ['Recipes one']),
    ]) {
      expect(inBlock(thread, find.text(title)), findsOneWidget);
      expect(inBlock(thread, find.text(thread)), findsOneWidget);
      expect(inBlock(thread, find.text('Revoke all')), findsOneWidget);
      for (final s in sentences) {
        expect(inBlock(thread, find.text(s)), findsOneWidget, reason: s);
      }
    }
    expect(inBlock('2', find.text('Recipes one')), findsNothing);
    // Everywhere first, its grants before any thread's block.
    final everywhere = y(tester, find.text('Everywhere'));
    for (final s in ['Everywhere one', 'Everywhere two']) {
      expect(y(tester, find.text(s)), greaterThan(everywhere));
      expect(
        y(tester, find.text(s)),
        lessThan(y(tester, find.byKey(const ValueKey('thread-2')))),
      );
    }
    expect(
      y(tester, find.byKey(const ValueKey('thread-2'))),
      lessThan(y(tester, find.byKey(const ValueKey('thread-5')))),
    );
    // The thread's root id is small, under its title.
    final id = tester.widget<Text>(inBlock('2', find.text('2')));
    expect(
      id.style?.fontSize,
      lessThan(
        tester
            .widget<Text>(inBlock('2', find.text('In “Trip planning”')))
            .style!
            .fontSize!,
      ),
    );
    expect(
      y(tester, inBlock('2', find.text('2'))),
      greaterThan(y(tester, inBlock('2', find.text('In “Trip planning”')))),
    );
  });

  testWidgets('revoke_all_calls_gateway', (tester) async {
    final gateway = FakeGateway()
      ..nextGrants = [
        grant(1),
        grant(2, scope: 'conversation', conversation: '2'),
      ];
    await pumpGrants(tester, gateway, [meta('2', 'Trip planning')]);
    gateway.nextGrants = [grant(1)];
    await tester.tap(inBlock('2', find.text('Revoke all')));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('revokeThreadGrants(2)'));
    expect(gateway.calls.where((c) => c == 'grants'), hasLength(2));
    expect(find.byKey(const ValueKey('thread-2')), findsNothing);
    expect(find.text('Grant 1'), findsOneWidget);
  });

  // Review Focus 5: a thread with no title, or not in the conversation list, still has its
  // block, its root id and a working "Revoke all".
  testWidgets('untitled_thread_fallback', (tester) async {
    final gateway = FakeGateway()
      ..nextGrants = [
        grant(1, scope: 'conversation', conversation: '9'),
        grant(2, scope: 'conversation', conversation: '7'),
      ];
    await pumpGrants(tester, gateway, [meta('7', '  ')]);
    for (final thread in ['9', '7']) {
      expect(
        inBlock(thread, find.text('In a conversation')),
        findsOneWidget,
        reason: thread,
      );
      expect(inBlock(thread, find.text(thread)), findsOneWidget);
    }
    expect(find.textContaining('“'), findsNothing);
    gateway.nextGrants = [grant(2, scope: 'conversation', conversation: '7')];
    await tester.tap(inBlock('9', find.text('Revoke all')));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('revokeThreadGrants(9)'));
    expect(find.byKey(const ValueKey('thread-9')), findsNothing);
    // A title that arrives later heads the block.
    gateway.conversationsController.add([meta('7', 'Later title')]);
    await tester.pumpAndSettle();
    expect(inBlock('7', find.text('In “Later title”')), findsOneWidget);
  });

  // Review fix: the runtime's title is untrusted; folded to one line (line breaks, control and
  // bidi characters gone) and never more than one line, so it cannot draw a fake heading.
  testWidgets('thread_title_one_line', (tester) async {
    final gateway = FakeGateway()
      ..nextGrants = [grant(1, scope: 'conversation', conversation: '2')];
    await pumpGrants(tester, gateway, [
      meta('2', 'Trip\n\nEverywhere\u202E\u0007 plan'),
    ]);
    final heading = inBlock('2', find.textContaining('Trip'));
    expect(heading, findsOneWidget);
    final text = tester.widget<Text>(heading);
    expect(text.data, 'In “Trip Everywhere plan”');
    expect(text.maxLines, 1);
    expect(text.overflow, TextOverflow.ellipsis);
    expect(find.text('Everywhere'), findsNothing);
  });

  // Design "Settings": Rust's sentence, the verb and path in monospace, Rust's status, the
  // keys note, and Revoke.
  testWidgets('row_sentence_path_status', (tester) async {
    const note = 'Requests here can use your saved key svc-token.';
    final gateway = FakeGateway()
      ..nextGrants = [
        const UiGrant(
          id: 42,
          verb: 'call',
          path: '/net/https/com.example.api/v1',
          matching: 'exact',
          sentence: 'Send requests that can change things at https://api.example.com/v1',
          status: 'Allow · This conversation',
          mode: 'allow',
          scope: 'conversation',
          conversation: '2',
          usesKeys: ['svc-token'],
          keysNote: note,
        ),
      ];
    await pumpGrants(tester, gateway, [meta('2', 'Trip planning')]);
    final row = find.byKey(const ValueKey(42));
    final lines = [
      'Send requests that can change things at https://api.example.com/v1',
      'call /net/https/com.example.api/v1',
      'Allow · This conversation',
      note,
      'Revoke',
    ];
    for (final (i, line) in lines.indexed) {
      final f = find.descendant(of: row, matching: find.text(line));
      expect(f, findsOneWidget, reason: line);
      if (i > 0) {
        final above = find.descendant(
          of: row,
          matching: find.text(lines[i - 1]),
        );
        expect(y(tester, f), greaterThan(y(tester, above)), reason: line);
      }
    }
    expect(
      tester
          .widget<Text>(find.text('call /net/https/com.example.api/v1'))
          .style
          ?.fontFamily,
      'monospace',
    );
    await tester.tap(find.descendant(of: row, matching: find.text('Revoke')));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('revokeGrant(42)'));
  });

  // P22: Device access's link opens the grants at the source's path or below it, under
  // `Permissions for <title>`; a sibling path that only starts with the same letters is not
  // below it.
  testWidgets('path_prefix_filters', (tester) async {
    final gateway = FakeGateway()
      ..nextGrants = [
        grant(1, path: '/fs/files/notes', sentence: 'Files'),
        grant(2, path: '/device/calendar', sentence: 'Every calendar'),
        grant(
          3,
          path: '/device/calendar/2',
          sentence: 'Work calendar',
          scope: 'conversation',
          conversation: '2',
        ),
        grant(4, path: '/device/calendarx/1', sentence: 'Not the calendar'),
      ];
    tester.view.physicalSize = const Size(800, 1600);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(
      MaterialApp(
        home: GrantsPage(
          gateway: gateway,
          host: FakeHost(),
          pathPrefix: '/device/calendar',
          title: 'Calendar',
        ),
      ),
    );
    gateway.conversationsController.add([meta('2', 'Trip planning')]);
    await tester.pumpAndSettle();
    expect(find.text('Permissions for Calendar'), findsOneWidget);
    expect(find.text('Permissions'), findsNothing);
    expect(find.text('Every calendar'), findsOneWidget);
    expect(inBlock('2', find.text('Work calendar')), findsOneWidget);
    expect(find.text('Files'), findsNothing);
    expect(find.text('Not the calendar'), findsNothing);
    // Nothing at the path: the empty state.
    gateway.nextGrants = [grant(1, path: '/fs/files/notes', sentence: 'Files')];
    await tester.tap(find.text('Revoke').first);
    await tester.pumpAndSettle();
    expect(find.text('No permissions granted.'), findsOneWidget);
  });

  // Review fix (Task 10): a filtered page never revokes a grant it hides. Its thread block has
  // no Revoke all (that would revoke the thread's hidden grants too); Revoke on a shown row
  // revokes that row only.
  testWidgets('filtered_never_revokes_hidden', (tester) async {
    final gateway = FakeGateway()
      ..nextGrants = [
        grant(
          1,
          path: '/device/calendar/2',
          sentence: 'Work calendar',
          scope: 'conversation',
          conversation: '2',
        ),
        grant(
          2,
          path: '/fs/files/notes',
          sentence: 'Hidden notes',
          scope: 'conversation',
          conversation: '2',
        ),
      ];
    tester.view.physicalSize = const Size(800, 1600);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(
      MaterialApp(
        home: GrantsPage(
          gateway: gateway,
          host: FakeHost(),
          pathPrefix: '/device/calendar',
          title: 'Calendar',
        ),
      ),
    );
    gateway.conversationsController.add([meta('2', 'Trip planning')]);
    await tester.pumpAndSettle();
    expect(inBlock('2', find.text('Work calendar')), findsOneWidget);
    expect(find.text('Hidden notes'), findsNothing);
    expect(find.text('Revoke all'), findsNothing);
    await tester.tap(inBlock('2', find.text('Revoke')));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('revokeGrant(1)'));
    expect(gateway.calls, isNot(contains('revokeGrant(2)')));
    expect(
      gateway.calls.where((c) => c.startsWith('revokeThreadGrants')),
      isEmpty,
    );
  });
}
