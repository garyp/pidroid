import 'dart:async';

// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/extension_card.dart';
import 'package:pidroid/trusted/trusted_frame.dart';

import 'chat_fixtures.dart';
import 'fake_gateway.dart';

Future<void> pumpCard(
  WidgetTester tester,
  UiExtensionProposal proposal,
  FakeGateway gateway,
) async {
  tester.view.physicalSize = const Size(400, 1000);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    MaterialApp(
      theme: ThemeData(colorSchemeSeed: Colors.indigo),
      home: Scaffold(
        body: SingleChildScrollView(
          padding: const EdgeInsets.all(12),
          child: ExtensionCard(proposal: proposal, gateway: gateway),
        ),
      ),
    ),
  );
  await tester.pumpAndSettle();
}

Finder inCard(Finder f) =>
    find.descendant(of: find.byType(ExtensionCard), matching: f);

void main() {
  testWidgets('install_calls_the_trusted_answer', (tester) async {
    final gateway = FakeGateway()..hold = Completer<void>();
    final proposal = updateProposal();
    await pumpCard(tester, proposal, gateway);
    expect(inCard(find.byType(TrustedFrame)), findsOneWidget);
    await tester.tap(find.widgetWithText(FilledButton, 'Install'));
    await tester.tap(find.widgetWithText(FilledButton, 'Install'));
    await tester.tap(find.widgetWithText(OutlinedButton, 'Reject'));
    await tester.pump();
    expect(gateway.calls, ['answerExtensionProposal(prop_1, true)']);
    gateway.hold!.complete();
    await tester.pumpAndSettle();
    expect(gateway.calls, ['answerExtensionProposal(prop_1, true)']);
  });

  testWidgets('reject_calls_the_trusted_answer', (tester) async {
    final gateway = FakeGateway();
    await pumpCard(tester, updateProposal(), gateway);
    await tester.tap(find.widgetWithText(OutlinedButton, 'Reject'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['answerExtensionProposal(prop_1, false)']);
  });

  testWidgets('install_failure_shows_and_reenables', (tester) async {
    final gateway = FakeGateway()
      ..failWith = UiError(
        code: 'failed',
        message: 'greeter 1.0.1: it failed to load: boom',
      );
    await pumpCard(tester, updateProposal(), gateway);
    await tester.tap(find.widgetWithText(FilledButton, 'Install'));
    await tester.pumpAndSettle();
    expect(find.text('greeter 1.0.1: it failed to load: boom'), findsOneWidget);
    expect(
      tester
          .widget<FilledButton>(find.widgetWithText(FilledButton, 'Install'))
          .onPressed,
      isNotNull,
    );
  });

  testWidgets('untrusted_text_is_plain', (tester) async {
    const md = '**bold** [x](http://e)';
    final gateway = FakeGateway();
    await pumpCard(
      tester,
      updateProposal(description: md, diff: '+$md'),
      gateway,
    );
    expect(inCard(find.text('The extension says')), findsOneWidget);
    // Literal text, as one plain Text: no Markdown, no link.
    expect(inCard(find.text(md)), findsOneWidget);
    expect(inCard(find.text('+$md')), findsOneWidget);
    expect(inCard(find.text('bold')), findsNothing);
    final says = tester.widget<Text>(inCard(find.text(md)));
    expect(says.data, md);
    expect(says.textSpan, isNull);
    for (final t in tester.widgetList<RichText>(
      inCard(find.byType(RichText)),
    )) {
      t.text.visitChildren((span) {
        expect(span is TextSpan ? span.recognizer : null, isNull);
        return true;
      });
    }
    await tester.tap(inCard(find.text(md)));
    await tester.pumpAndSettle();
    expect(gateway.calls, isEmpty);
  });

  testWidgets('update_title_and_diff_markers', (tester) async {
    final gateway = FakeGateway();
    await pumpCard(tester, updateProposal(), gateway);
    expect(inCard(find.text('Update greeter 1.0.0 → 1.0.1?')), findsOneWidget);
    expect(inCard(find.text('Capabilities')), findsOneWidget);
    expect(
      inCard(find.text('  greet: Write files at {args.path}')),
      findsOneWidget,
    );
    expect(
      inCard(find.text('+ greet: Connect to https://api.example.com')),
      findsOneWidget,
    );
    expect(
      inCard(find.text('− greet: Read files at {args.path}')),
      findsOneWidget,
    );
    expect(inCard(find.text('Files: 3')), findsOneWidget);
    expect(inCard(find.text('Source changes')), findsOneWidget);
    expect(
      inCard(find.text('Tests: passed: 2 tests in 1.4 s')),
      findsOneWidget,
    );
    expect(inCard(find.text('Digest: 0123456789ab')), findsOneWidget);
    final diff = tester.widget<Text>(
      inCard(find.byKey(const ValueKey('extension-diff'))),
    );
    expect(diff.style?.fontFamily, 'monospace');
    expect(diff.data, contains('-const GREETING = "Hello";'));
    expect(diff.data, contains('+const GREETING = "Hi";'));
    await expectLater(
      find.byType(ExtensionCard),
      matchesGoldenFile('goldens/extension_card.png'),
    );
  });

  testWidgets('install_title', (tester) async {
    final p = updateProposal();
    await pumpCard(
      tester,
      UiExtensionProposal(
        id: p.id,
        name: p.name,
        version: '1.0.0',
        description: null,
        digest12: p.digest12,
        capabilities: const [],
        files: p.files,
        diff: p.diff,
        diffTruncated: 0,
        tests: p.tests,
      ),
      FakeGateway(),
    );
    expect(inCard(find.text('Install greeter 1.0.0?')), findsOneWidget);
    expect(inCard(find.text('The extension says')), findsNothing);
    expect(inCard(find.text('None')), findsOneWidget);
  });

  testWidgets('long_diff_collapses_then_shows_all', (tester) async {
    final lines = [for (var i = 0; i < 100; i++) '+line $i'];
    await pumpCard(
      tester,
      updateProposal(diff: lines.join('\n')),
      FakeGateway(),
    );
    Text diff() => tester.widget<Text>(
      inCard(find.byKey(const ValueKey('extension-diff'))),
    );
    expect(diff().data!.split('\n'), lines.take(collapsedDiffLines).toList());
    await tester.ensureVisible(find.text('Show all (100 lines)'));
    await tester.tap(find.text('Show all (100 lines)'));
    await tester.pumpAndSettle();
    expect(diff().data!.split('\n'), lines);
    expect(find.textContaining('Show all'), findsNothing);
  });
}
