import 'dart:async';

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/diff_screen.dart';
import 'package:pidroid/trusted/diff_text.dart';

import 'fake_gateway.dart';

UiDiffLine row(String text, {String kind = 'added', bool continued = false}) =>
    UiDiffLine(kind: kind, text: text, continued: continued);

/// [chunks] chunks of [rows] lines each, `+c<chunk> l<line>`.
List<List<UiDiffLine>> diffOf(int chunks, int rows) => [
  for (var c = 0; c < chunks; c++)
    [for (var l = 0; l < rows; l++) row('+c$c l$l')],
];

UiDiffFile file(String shown, int firstChunk) => UiDiffFile(
  shown: shown,
  change: 'added',
  added: 1,
  removed: 0,
  binary: false,
  firstChunk: firstChunk,
);

Future<FakeHost> pumpScreen(WidgetTester tester, FakeGateway gateway) async {
  tester.view.physicalSize = const Size(400, 800);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  final host = FakeHost();
  await tester.pumpWidget(
    MaterialApp(
      home: DiffScreen(
        of: const UiDiffOf(kind: 'review', id: 'prop_1'),
        digest: 'digest1',
        title: 'Install greeter 1.0.0?',
        gateway: gateway,
        host: host,
      ),
    ),
  );
  await tester.pumpAndSettle();
  return host;
}

Finder line(String text) => find.textContaining(text, findRichText: true);

List<String> fetched(FakeGateway g) => [
  for (final c in g.calls)
    if (c.startsWith('diffChunk')) c,
];

void main() {
  testWidgets('fetches_only_near_chunks_and_reaches_the_last_line', (
    tester,
  ) async {
    final gateway = FakeGateway()..nextDiffChunks = diffOf(30, 40);
    final host = await pumpScreen(tester, gateway);
    expect(line('c0 l0'), findsOneWidget);
    expect(fetched(gateway).length, lessThan(4));
    expect(host.shieldCalls, ['setCardShield(true)']);
    expect(find.byType(FilledButton), findsNothing);
    final scroll = find.byType(Scrollable).last;
    await tester.scrollUntilVisible(
      line('c29 l39'),
      600,
      scrollable: scroll,
      maxScrolls: 200,
    );
    expect(line('c29 l39'), findsOneWidget);
    // Far chunks are dropped, and come back when scrolled to.
    expect(line('c0 l0'), findsNothing);
    await tester.scrollUntilVisible(
      line('c0 l0'),
      -600,
      scrollable: scroll,
      maxScrolls: 200,
    );
    expect(line('c0 l0'), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
    expect(host.shieldCalls.last, 'setCardShield(false)');
  });

  testWidgets('a_line_of_many_rows_shows_every_row', (tester) async {
    final gateway = FakeGateway()
      ..nextDiffChunks = [
        for (var c = 0; c < 4; c++)
          [
            for (var i = 0; i < 4; i++)
              row('part$c.$i ${'x ' * 900}', continued: c + i > 0),
          ],
      ];
    await pumpScreen(tester, gateway);
    await tester.scrollUntilVisible(
      line('part3.3'),
      600,
      scrollable: find.byType(Scrollable).last,
      maxScrolls: 200,
    );
    expect(line('part3.3'), findsOneWidget);
  });

  testWidgets('a_replaced_change_says_so', (tester) async {
    final gateway = FakeGateway()..nextDiffDigest = 'digest2';
    await pumpScreen(tester, gateway);
    expect(
      find.text('This change was replaced. Go back to the card.'),
      findsOneWidget,
    );
    expect(fetched(gateway), isEmpty);
  });

  testWidgets('a_change_replaced_while_open_refuses_the_next_chunk', (
    tester,
  ) async {
    final gateway = FakeGateway()..nextDiffChunks = diffOf(10, 40);
    await pumpScreen(tester, gateway);
    gateway.nextDiffDigest = 'digest2';
    await tester.drag(find.byType(CustomScrollView), const Offset(0, -2500));
    await tester.pumpAndSettle();
    expect(
      find.text('This change was replaced. Go back to the card.'),
      findsOneWidget,
    );
    expect(find.byType(DiffText), findsNothing);
  });

  testWidgets('a_refused_fetch_shows_its_message', (tester) async {
    final gateway = FakeGateway()
      ..nextDiffChunks = diffOf(2, 3)
      ..failOn['diffChunk'] = const UiError(
        code: 'failed',
        message: 'Not enough storage to show this diff.',
      );
    await pumpScreen(tester, gateway);
    expect(find.text('Not enough storage to show this diff.'), findsOneWidget);
  });

  testWidgets('the_file_list_jumps_to_a_files_first_chunk', (tester) async {
    final gateway = FakeGateway()
      ..nextDiffChunks = diffOf(30, 40)
      // The fake pages two at a time: the third is on the next page.
      ..nextDiffFiles = [file('a.ts', 0), file('b.ts', 10), file('c.ts', 20)];
    await pumpScreen(tester, gateway);
    await tester.tap(find.text(jumpToFileLabel));
    await tester.pumpAndSettle();
    await tester.tap(find.text('c.ts'));
    await tester.pumpAndSettle();
    expect(line('c20 l0'), findsOneWidget);
    expect(find.text('c.ts'), findsNothing);
    expect(fetched(gateway), isNot(contains('diffChunk(10)')));
    // The lines before are above.
    await tester.drag(find.byType(CustomScrollView), const Offset(0, 300));
    await tester.pumpAndSettle();
    expect(line('c19 l39'), findsOneWidget);
    await tester.tap(find.text(jumpToFileLabel));
    await tester.pumpAndSettle();
    await tester.tap(find.text('a.ts'));
    await tester.pumpAndSettle();
    expect(line('c0 l0'), findsOneWidget);
  });

  testWidgets('a_file_left_out_after_a_crash_is_compared_again_when_asked', (
    tester,
  ) async {
    final gateway = FakeGateway()
      ..nextDiffChunks = [
        [row('+first')],
        [row('PiDroid closed while comparing this file: b', kind: 'closed')],
      ]
      ..diffChunksAfterRetry = [
        [row('+first')],
        [row('+compared')],
      ];
    await pumpScreen(tester, gateway);
    expect(find.text(tryAgainLabel), findsOneWidget);
    expect(line('+compared'), findsNothing);
    await tester.tap(find.text(tryAgainLabel));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('retryDiff(prop_1, digest1)'));
    expect(line('+compared'), findsOneWidget);
    expect(find.text(tryAgainLabel), findsNothing);
  });

  testWidgets('a_page_of_files_asked_for_before_a_retry_is_dropped', (
    tester,
  ) async {
    final gateway = FakeGateway()
      ..nextDiffChunks = [
        [row('PiDroid closed', kind: 'closed')],
      ]
      ..nextDiffFiles = [file('a.ts', 0), file('b.ts', 0), file('c.ts', 0)];
    await pumpScreen(tester, gateway);
    final held = gateway.holdFiles = Completer<void>();
    await tester.tap(find.text(jumpToFileLabel));
    await tester.pump();
    gateway.nextDiffFiles = [file('x.ts', 0), file('y.ts', 0)];
    await tester.tap(find.text(tryAgainLabel));
    await tester.pumpAndSettle();
    held.complete();
    await tester.pumpAndSettle();
    await tester.tap(find.text(jumpToFileLabel));
    await tester.pumpAndSettle();
    expect(find.text('x.ts'), findsOneWidget);
    expect(find.text('y.ts'), findsOneWidget);
    expect(find.text('c.ts'), findsNothing);
  });

  testWidgets('a_refused_retry_shows_its_message', (tester) async {
    final gateway = FakeGateway()
      ..nextDiffChunks = [
        [row('PiDroid closed', kind: 'closed')],
      ]
      ..failOn['retryDiff'] = const UiError(
        code: 'invalid',
        message: 'This change was replaced. Go back to the card.',
      );
    await pumpScreen(tester, gateway);
    await tester.tap(find.text(tryAgainLabel));
    await tester.pumpAndSettle();
    expect(
      find.text('This change was replaced. Go back to the card.'),
      findsOneWidget,
    );
  });

  testWidgets('one_file_has_no_list', (tester) async {
    final gateway = FakeGateway()
      ..nextDiffChunks = diffOf(1, 3)
      ..nextDiffFiles = [file('a.ts', 0)];
    await pumpScreen(tester, gateway);
    expect(find.text(jumpToFileLabel), findsNothing);
  });

  testWidgets('a_selection_across_chunks_copies_with_a_line_break', (
    tester,
  ) async {
    String? copied;
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.platform,
      (call) async {
        if (call.method == 'Clipboard.setData') {
          copied = (call.arguments as Map)['text'] as String;
        }
        return null;
      },
    );
    final gateway = FakeGateway()..nextDiffChunks = diffOf(2, 3);
    await pumpScreen(tester, gateway);
    final first = tester.getRect(find.byType(DiffText).first);
    final second = tester.getRect(find.byType(DiffText).last);
    final drag = await tester.startGesture(
      first.topLeft + const Offset(1, 1),
      kind: PointerDeviceKind.mouse,
    );
    await tester.pump();
    await drag.moveTo(second.bottomRight - const Offset(1, 1));
    await tester.pump();
    await drag.up();
    await tester.pump();
    await tester.sendKeyDownEvent(LogicalKeyboardKey.control);
    await tester.sendKeyEvent(LogicalKeyboardKey.keyC);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.control);
    await tester.pump();
    expect(copied, '+c0 l0\n+c0 l1\n+c0 l2\n+c1 l0\n+c1 l1\n+c1 l2');
  });

  test(
    'a_split_line_gets_no_word_emphasis_and_keeps_its_neighbours_paired',
    () {
      final lines = [
        ('removed', '-aaa bbb'),
        ('removed', 'ccc ddd'),
        ('removed', '-keep this old'),
        ('added', '+aaa zzz'),
        ('added', 'ccc yyy'),
        ('added', '+keep this new'),
      ];
      final out = wordEmphasis(lines, {1, 4});
      expect([out[0], out[1], out[3], out[4]], everyElement(isEmpty));
      expect(out[2], [(11, 14)]);
      expect(out[5], [(11, 14)]);
    },
  );
}
