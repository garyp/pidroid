import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:a2ui_flutter/a2ui_flutter.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/conversation/conversation_page.dart';
import 'package:pidroid/conversation/inline_surface.dart';
import 'package:pidroid/conversation/tool_view.dart';
import 'package:pidroid/home/home_page.dart';
import 'package:pidroid/home/surface_view.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'chat_fixtures.dart';
import 'fake_gateway.dart';
import 'surfaces.dart';
import 'upstream_data.dart';

/// Plan 1d Task 16: each surface host sends what its renderer sends the agent (a2ui_core's
/// `outboundListener` with `unifiedOutbound: true`), as `toJson()` with the host context,
/// through `Gateway.sendUiMessage`.

/// The first surface [messages] create, or the one an update names.
String surfaceOf(List<Map<String, Object?>> messages) =>
    messages
            .map((m) => m['createSurface'])
            .whereType<Map<String, Object?>>()
            .firstOrNull?['surfaceId']
        as String? ??
    (messages.first.values.whereType<Map<String, Object?>>().first['surfaceId']!
        as String);

Future<void> pumpInline(
  WidgetTester tester,
  FakeGateway gateway,
  List<Map<String, Object?>> messages,
) async {
  await tester.pumpWidget(
    withSurfaceServices(
      gateway: gateway,
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            child: InlineSurface(
              surfaceId: surfaceOf(messages),
              messages: messages,
              conversationId: '1',
              renderId: '7',
              gateway: gateway,
            ),
          ),
        ),
      ),
    ),
  );
  await tester.pumpAndSettle();
}

/// The widgets of A2UI component [id] (upstream `adapter_harness.dart` `_findNodeView`).
Finder nodeView(String id) => find.byWidgetPredicate(
  (w) =>
      (w.key == NodeKey(id) ||
          (w.key is NodeKey &&
              (w.key! as NodeKey).value.startsWith('$id-['))) &&
      w is! KeyedSubtree &&
      w is! Flexible,
);

/// Whether [actual] equals [expected], where `{$match: any}` matches anything (the e2e
/// files' matcher, used for timestamps and generated text).
bool matchesExpected(Object? expected, Object? actual) {
  if (expected is Map && expected[r'$match'] == 'any') return true;
  if (expected is Map) {
    return actual is Map &&
        actual.length == expected.length &&
        expected.entries.every(
          (e) =>
              actual.containsKey(e.key) &&
              matchesExpected(e.value, actual[e.key]),
        );
  }
  if (expected is List) {
    return actual is List &&
        actual.length == expected.length &&
        [
          for (var i = 0; i < expected.length; i++)
            matchesExpected(expected[i], actual[i]),
        ].every((ok) => ok);
  }
  return expected == actual;
}

/// A pinned surface with a `save` button in conversation `7`.
UiSurface saveSurface() => UiSurface(
  id: 'srf_save',
  catalogId: 'https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json',
  componentsJson: jsonEncode([
    {
      'id': 'root',
      'component': 'Button',
      'child': 'label',
      'action': {
        'event': {
          'name': 'save',
          'context': {
            'n': {'@path': '/n'},
          },
          'userMessage': 'Saved it',
        },
      },
    },
    {'id': 'label', 'component': 'Text', 'text': 'Save'},
  ]),
  dataJson: jsonEncode({'n': 1}),
  surfaceKey: 'notes',
  conversationId: '7',
);

Future<void> pumpHome(
  WidgetTester tester,
  FakeGateway gateway,
  List<UiSurface> surfaces,
) async {
  await tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: HomePage(gateway: gateway, host: FakeHost()),
      ),
    ),
  );
  gateway.homeController.add(surfaces);
  await tester.pumpAndSettle();
}

void main() {
  group('upstream_e2e_outbound', () {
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
          final gateway = FakeGateway();
          final wire = <Map<String, Object?>>[];
          var checked = 0;
          for (final turn
              in (scenario['turns']! as List).cast<Map<String, Object?>>()) {
            final parts = (turn['expectWire']! as List)
                .cast<Map<String, Object?>>()
                .where((p) => p['a2ui'] != null)
                .toList();
            if (parts.isEmpty) continue;
            for (final p in parts) {
              wire.addAll((p['a2ui']! as List).cast<Map<String, Object?>>());
            }
            final before = gateway.uiMessages.length;
            await pumpInline(tester, gateway, List.of(wire));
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
            await tester.pumpAndSettle();
            if (turn['expectOutbound'] case final List expected) {
              final sent = gateway.uiMessages.skip(before).toList();
              for (final m in sent) {
                expect(m.conversationId, '1');
                expect(m.surfaceKey, surfaceOf(wire));
              }
              final got = [for (final m in sent) jsonDecode(m.messageJson)];
              expect(
                matchesExpected(expected, got),
                isTrue,
                reason: 'expected $expected, sent $got',
              );
              checked++;
            }
          }
          expect(checked, greaterThan(0));
        });
      }
    }
  });

  testWidgets('home_button_sends_action', (tester) async {
    final gateway = FakeGateway();
    await pumpHome(tester, gateway, [saveSurface()]);
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(gateway.uiMessages, hasLength(1));
    final m = gateway.uiMessages.single;
    expect((m.surfaceKey, m.conversationId), ('notes', '7'));
    final json = jsonDecode(m.messageJson) as Map<String, Object?>;
    expect(json['version'], '1.0');
    final action = json['action']! as Map<String, Object?>;
    expect(action['name'], 'save');
    // Rebuilt under the surfaceId it was pinned from, so the agent knows it.
    expect(action['surfaceId'], 'notes');
    expect(action['context'], {'n': 1});
    expect(action['userMessage'], 'Saved it');
  });

  testWidgets('inline_error_forwarded_home_error_not', (tester) async {
    final gateway = FakeGateway();
    await pumpHome(tester, gateway, [fixtureSurface('broken')]);
    expect(find.byType(BrokenSurface), findsOneWidget);
    expect(gateway.uiMessages, isEmpty);

    final inline = FakeGateway();
    await pumpInline(tester, inline, [
      {
        'version': '1.0',
        'updateComponents': {
          'surfaceId': 'missing',
          'components': [
            {'id': 'root', 'component': 'Text', 'text': 'hi'},
          ],
        },
      },
    ]);
    expect(find.byType(BrokenSurface), findsOneWidget);
    expect(inline.uiMessages, hasLength(1));
    final m = inline.uiMessages.single;
    expect((m.surfaceKey, m.conversationId), ('missing', '1'));
    // The render that drew it, so the runtime reports each render once.
    expect(m.renderId, '7');
    final json = jsonDecode(m.messageJson) as Map<String, Object?>;
    expect((json['error']! as Map)['code'], 'INTEGRITY_ERROR');
  });

  testWidgets('action_refusal_shown', (tester) async {
    final gateway = FakeGateway()
      ..failOn['sendUiMessage'] = const UiError(
        code: 'invalid',
        message: 'a surface message is at most 16384 bytes',
      );
    await pumpHome(tester, gateway, [saveSurface()]);
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(
      find.text('a surface message is at most 16384 bytes'),
      findsOneWidget,
    );
  });

  testWidgets('action_refusal_shown_after_the_surface_is_gone', (tester) async {
    final answer = Completer<void>();
    final gateway = FakeGateway()
      ..failOn['sendUiMessage'] = const UiError(
        code: 'invalid',
        message: 'the runtime refused it',
      );
    await pumpHome(tester, gateway, [saveSurface()]);
    gateway.hold = answer;
    await tester.tap(find.text('Save'));
    await tester.pump();
    gateway.homeController.add([]);
    await tester.pumpAndSettle();
    expect(find.text('Save'), findsNothing);
    answer.complete();
    await tester.pumpAndSettle();
    expect(find.text('the runtime refused it'), findsOneWidget);
  });

  // Owner: never fall back silently. An action to a conversation whose model is gone asks
  // for a model for that conversation, then goes again.
  testWidgets('action_model_unavailable_requires_pick', (tester) async {
    final gateway = FakeGateway()
      ..modelsResult = [haikuModel, sonnetModel]
      ..failOnce['sendUiMessage'] = const UiError(
        code: 'model_unavailable',
        message:
            "This conversation's model is no longer available; choose another",
      );
    await pumpHome(tester, gateway, [saveSurface()]);
    gateway.calls.clear();
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Claude Haiku 5.5'));
    await tester.pump();
    await tester.tap(find.widgetWithText(ChoiceChip, 'off'));
    await tester.pump();
    await tester.tap(find.widgetWithText(FilledButton, 'Continue'));
    await tester.pumpAndSettle();
    expect(gateway.calls, [
      'sendUiMessage(notes)',
      'models',
      // A default is stored: no `Also make this the default` switch.
      'defaultAgent',
      'configureConversation(7, claude-haiku-5-5, off)',
      'sendUiMessage(notes)',
    ]);
  });

  testWidgets('tool_view_action_key', (tester) async {
    final gateway = FakeGateway();
    final view = UiToolView(
      ext: 'a2ui',
      ver: '1.0.0',
      tool: 'probe',
      displayName: 'Probe',
      icon: 'tool',
      summary: '',
      componentsJson: jsonEncode([
        {
          'id': 'root',
          'component': 'Button',
          'child': 'label',
          'action': {
            'event': {'name': 'again'},
          },
        },
        {'id': 'label', 'component': 'Text', 'text': 'Again'},
      ]),
      builtin: true,
    );
    await tester.pumpWidget(
      withSurfaceServices(
        gateway: gateway,
        MaterialApp(
          home: Scaffold(
            body: ToolViewSurface(
              view: view,
              call: const UiToolCall(
                callId: 'toolu_9',
                name: 'probe',
                done: true,
                isError: false,
              ),
              status: 'done',
              surfaceKey: 'tool:8:toolu_9',
              conversationId: '3',
            ),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.text('Again'));
    await tester.pumpAndSettle();
    final m = gateway.uiMessages.single;
    expect((m.surfaceKey, m.conversationId), ('tool:8:toolu_9', '3'));
  });

  testWidgets('pin_without_conversation_sends_nothing', (tester) async {
    final gateway = FakeGateway();
    final s = saveSurface();
    await pumpHome(tester, gateway, [
      UiSurface(
        id: s.id,
        catalogId: s.catalogId,
        componentsJson: s.componentsJson,
        dataJson: s.dataJson,
        surfaceKey: s.surfaceKey,
      ),
    ]);
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(gateway.uiMessages, isEmpty);
  });

  testWidgets('action_turn_marked', (tester) async {
    final gateway = FakeGateway();
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: ConversationPage(gateway: gateway, host: FakeHost()),
        ),
      ),
    );
    gateway.conversationController.add(
      conversation([
        userItem('u1', 'typed by me'),
        const UiItem(
          key: 'u2',
          kind: UiItemKind.user,
          text: 'Saved it',
          origin: 'action',
          redacted: false,
          truncatedBytes: 0,
        ),
      ]),
    );
    gateway.liveController.add(live());
    await tester.pumpAndSettle();
    final marker = find.text('Action');
    expect(marker, findsOneWidget);
    // PiDroid's chrome: outside the agent box, which holds the agent-written text.
    expect(
      find.ancestor(of: marker, matching: find.byType(AgentContentFrame)),
      findsNothing,
    );
    expect(
      find.ancestor(
        of: find.textContaining('Saved it', findRichText: true).first,
        matching: find.byType(AgentContentFrame),
      ),
      findsOneWidget,
    );
  });

  testWidgets('scheduled_origin_shows_marker', (tester) async {
    final gateway = FakeGateway();
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: ConversationPage(gateway: gateway, host: FakeHost()),
        ),
      ),
    );
    gateway.conversationController.add(
      conversation([
        const UiItem(
          key: 'u1',
          kind: UiItemKind.user,
          text: 'Scheduled: Water plants',
          origin: 'scheduled',
          redacted: false,
          truncatedBytes: 0,
        ),
      ]),
    );
    gateway.liveController.add(live());
    await tester.pumpAndSettle();
    final marker = find.text('Scheduled');
    expect(marker, findsOneWidget);
    expect(find.byIcon(Icons.schedule), findsOneWidget);
    expect(
      find.ancestor(of: marker, matching: find.byType(AgentContentFrame)),
      findsNothing,
    );
  });

  testWidgets('an_extensions_message_is_labelled_beside_a_typed_one', (
    tester,
  ) async {
    final gateway = FakeGateway();
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: ConversationPage(gateway: gateway, host: FakeHost()),
        ),
      ),
    );
    gateway.conversationController.add(
      conversation([
        userItem('u1', 'typed by me'),
        const UiItem(
          key: 'u2',
          kind: UiItemKind.user,
          text: 'Review the diff',
          origin: 'extension',
          ext: 'review',
          redacted: false,
          truncatedBytes: 0,
        ),
      ]),
    );
    gateway.liveController.add(live());
    await tester.pumpAndSettle();
    final marker = find.text('via review');
    expect(marker, findsOneWidget);
    expect(find.byKey(const ValueKey('origin')), findsOneWidget);
    expect(find.byIcon(Icons.extension_outlined), findsOneWidget);
    expect(
      find.ancestor(of: marker, matching: find.byType(AgentContentFrame)),
      findsNothing,
    );
  });
}
