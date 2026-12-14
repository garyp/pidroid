import 'dart:convert';
import 'dart:io';

import 'package:a2ui_flutter/a2ui_flutter.dart';
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/conversation/inline_surface.dart';
import 'package:pidroid/home/surface_view.dart';

import 'fake_gateway.dart';
import 'upstream_data.dart';
import 'surfaces.dart';

/// The renderer against upstream's own data (1d-R18, upstream-a2ui.md P1 "Conformance
/// fixtures"), through PiDroid's catalog in an [InlineSurface]: the 43 basic-catalog
/// examples (upstream runs the same set against `basicCatalog`,
/// a2ui_flutter-0.5.0 `test/catalog/basic/examples_test.dart`), the e2e scenarios
/// (`test/e2e_scenarios_test.dart`; `expectOutbound` is Task 16's), and PiDroid's override
/// fixtures (`core/schema/tests/a2ui/fixtures`).

/// The first surface [messages] create.
String surfaceOf(List<Map<String, Object?>> messages) =>
    messages
            .map((m) => m['createSurface'])
            .whereType<Map<String, Object?>>()
            .firstOrNull?['surfaceId']
        as String? ??
    // An update with no create (missing_surface_error): its surface.
    (messages.first.values.whereType<Map<String, Object?>>().first['surfaceId']!
        as String);

List<Map<String, Object?>> messagesOf(Object? list) =>
    (list! as List).cast<Map<String, Object?>>();

Future<void> pumpInline(
  WidgetTester tester,
  List<Map<String, Object?>> messages,
) async {
  await tester.pumpWidget(
    withSurfaceServices(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            child: RepaintBoundary(
              key: const ValueKey('inline'),
              child: InlineSurface(
                surfaceId: surfaceOf(messages),
                messages: messages,
                conversationId: '1',
                renderId: '7',
                gateway: FakeGateway(),
              ),
            ),
          ),
        ),
      ),
    ),
  );
  await tester.pumpAndSettle();
}

/// The widgets of A2UI component [id], or of its template instances `<id>-[i]` (upstream
/// `adapter_harness.dart` `_findNodeView`).
Finder nodeView(String id) => find.byWidgetPredicate(
  (w) =>
      (w.key == NodeKey(id) ||
          (w.key is NodeKey &&
              (w.key! as NodeKey).value.startsWith('$id-['))) &&
      w is! KeyedSubtree &&
      w is! Flexible,
);

void main() {
  final examples =
      Directory('$upstreamDir/examples')
          .listSync()
          .whereType<File>()
          .where((f) => f.path.endsWith('.json'))
          .toList()
        ..sort((a, b) => a.path.compareTo(b.path));

  group('upstream_examples_render', () {
    test('finds_43', () => expect(examples, hasLength(43)));
    for (final file in examples) {
      final name = file.uri.pathSegments.last;
      testWidgets(name, (tester) async {
        final doc = jsonDecode(file.readAsStringSync()) as Map<String, Object?>;
        await pumpInline(tester, messagesOf(doc['messages']));
        expect(tester.takeException(), isNull);
        expect(find.byType(BrokenSurface), findsNothing);
        expect(
          find.descendant(
            of: find.byType(A2uiSurface),
            matching: find.byType(Text),
          ),
          findsWidgets,
        );
      });
    }
  });

  for (final name in ['login-form', 'flight-status']) {
    testWidgets('golden_$name', (tester) async {
      tester.view.physicalSize = const Size(400, 800);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      final doc = jsonDecode(
        File('$upstreamDir/examples/$name.json').readAsStringSync(),
      ) as Map<String, Object?>;
      await pumpInline(tester, messagesOf(doc['messages']));
      await expectLater(
        find.byKey(const ValueKey('inline')),
        matchesGoldenFile('goldens/example_$name.png'),
      );
    });
  }

  group('e2e_scenarios_render', () {
    final files =
        Directory('$upstreamDir/e2e')
            .listSync()
            .whereType<File>()
            .where((f) => f.path.endsWith('.yaml'))
            .toList()
          ..sort((a, b) => a.path.compareTo(b.path));
    test('finds_4', () => expect(files, hasLength(4)));
    for (final file in files) {
      for (final scenario
          in (loadYamlFile(file.path)! as List).cast<Map<String, Object?>>()) {
        testWidgets(scenario['name']! as String, (tester) async {
          // Each turn renders the wire so far in one surface: PiDroid's render_ui calls are
          // self-contained, so an update turn is checked on top of the turns before it.
          final wire = <Map<String, Object?>>[];
          for (final turn
              in (scenario['turns']! as List).cast<Map<String, Object?>>()) {
            final parts = (turn['expectWire']! as List)
                .cast<Map<String, Object?>>()
                .where((p) => p['a2ui'] != null)
                .toList();
            if (parts.isEmpty) continue;
            for (final p in parts) {
              wire.addAll(messagesOf(p['a2ui']));
            }
            await pumpInline(tester, List.of(wire));
            expect(tester.takeException(), isNull);
            final trees = (turn['expectViewTree'] as Map?) ?? const {};
            if (trees.values.contains(null)) {
              // A surface the scenario expects not to exist: nothing renders.
              expect(find.byType(BrokenSurface), findsOneWidget);
              expect(find.byType(A2uiSurface), findsNothing);
              continue;
            }
            expect(find.byType(BrokenSurface), findsNothing);
            for (final op
                in ((turn['uiOps'] as List?) ?? const [])
                    .cast<Map<String, Object?>>()) {
              final target = nodeView(op['targetNode']! as String).first;
              switch (op['op']) {
                case 'user_input':
                  await tester.enterText(
                    find.descendant(
                      of: target,
                      matching: find.byType(TextField),
                    ),
                    op['inputValue']! as String,
                  );
                case 'user_gesture':
                  await tester.ensureVisible(target);
                  await tester.tap(target);
                default:
                  fail('unsupported op ${op['op']}');
              }
              await tester.pump();
            }
            expect(tester.takeException(), isNull);
            final models = (turn['expectDataModel'] as Map?) ?? const {};
            for (final MapEntry(key: id, value: data) in models.entries) {
              final surface = tester
                  .widget<A2uiSurface>(find.byType(A2uiSurface))
                  .surface;
              expect(surface.id, id);
              expect(surface.dataModel.get('/'), data);
            }
          }
        });
      }
    }
  });

  group('pidroid_overrides', () {
    final fixtures =
        Directory('../core/schema/tests/a2ui/fixtures')
            .listSync()
            .whereType<File>()
            .where((f) => f.path.endsWith('.json'))
            .toList()
          ..sort((a, b) => a.path.compareTo(b.path));
    for (final file in fixtures) {
      testWidgets(file.uri.pathSegments.last, (tester) async {
        final fixture =
            jsonDecode(file.readAsStringSync()) as Map<String, Object?>;
        await pumpInline(tester, messagesOf(fixture['messages']));
        expect(find.byType(BrokenSurface), findsNothing);
        final expected = (fixture['expectText']! as List).cast<String>();
        // `tap`: a trigger to tap first. What it opens must show inside the agent's box, with
        // no sheet or dialog: PiDroid's inline Modal, not upstream's overlay.
        if (fixture['tap'] case final String tap) {
          // The tap reveals something: some expected text is hidden until then.
          final hidden = expected.where(
            (t) =>
                find.textContaining(t, findRichText: true).evaluate().isEmpty,
          );
          expect(hidden, isNotEmpty);
          if (file.uri.pathSegments.last == 'inline_modal.json') {
            expect(hidden, contains('Shipped on 2026-11-20'));
          }
          final barriers = find.byType(ModalBarrier).evaluate().length;
          await tester.tap(find.text(tap));
          await tester.pumpAndSettle();
          expect(find.byType(ModalBarrier), findsNWidgets(barriers));
          expect(find.byType(BottomSheet), findsNothing);
          expect(find.byType(Dialog), findsNothing);
        }
        for (final text in expected) {
          final found = find.textContaining(text, findRichText: true);
          expect(found, findsWidgets, reason: text);
          expect(
            find.ancestor(
              of: found.first,
              matching: find.byType(AgentContentFrame),
            ),
            findsOneWidget,
            reason: text,
          );
        }
      });
    }
  });
}
