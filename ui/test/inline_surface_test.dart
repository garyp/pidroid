import 'dart:convert';

// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/conversation/inline_surface.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'chat_fixtures.dart';
import 'conversation_test.dart' show pumpChat;
import 'fake_gateway.dart';

const basicId =
    'https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json';

/// A done render_ui item [callId] creating surface [surfaceId] (`main`): a heading [title]
/// and a text field bound to `/name`.
UiItem renderUi(
  String callId,
  String title, {
  String surfaceId = 'main',
  String? key,
  String? resultId,
}) => toolItem(
  callId,
  key: key,
  resultId: resultId,
  name: 'render_ui',
  argsJson: '{"ui":"<a2ui>…</a2ui>"}',
  text: 'Shown: main.',
  detailsJson: jsonEncode({
    'messages': [
      {
        'version': '1.0',
        'createSurface': {
          'surfaceId': surfaceId,
          'catalogId': basicId,
          'components': [
            {
              'id': 'root',
              'component': 'Column',
              'children': ['title', 'name'],
            },
            {'id': 'title', 'component': 'Text', 'text': title},
            {
              'id': 'name',
              'component': 'TextField',
              'label': 'Name',
              'value': {'@path': '/name'},
            },
          ],
          'dataModel': {'name': ''},
        },
      },
    ],
    'surfaceIds': [surfaceId],
    '_pidroid': {'ext': 'a2ui', 'ver': '1.0.0'},
  }),
);

void main() {
  test('latest_surface_calls', () {
    final conv = conversation([
      renderUi('c1', 'First'),
      userItem('u', 'again'),
      renderUi('c2', 'Second'),
      toolItem('c3', name: 'render_ui', isError: true, text: 'bad'),
    ]);
    expect(latestSurfaceCalls(conv), {'main': 'tool:c2'});
  });

  testWidgets('latest_call_wins', (tester) async {
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([renderUi('c1', 'First'), renderUi('c2', 'Second')]),
    );
    expect(find.text('Replaced below'), findsOneWidget);
    expect(find.text('First'), findsNothing);
    expect(find.text('Second'), findsOneWidget);
    expect(find.byType(InlineSurface), findsOneWidget);
    // The older row is above the newer one.
    expect(
      tester.getTopLeft(find.text('Replaced below')).dy,
      lessThan(tester.getTopLeft(find.text('Second')).dy),
    );
  });

  testWidgets('reused_call_id_shows_both', (tester) async {
    // Call ids repeat across turns (openai-completions writes "" for a missing id); Rust keys
    // items by entry and call id.
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([
        renderUi('', 'First', surfaceId: 'a', key: 'tool:2:'),
        renderUi('', 'Second', surfaceId: 'b', key: 'tool:5:'),
      ]),
    );
    expect(find.text('First'), findsOneWidget);
    expect(find.text('Second'), findsOneWidget);
    expect(find.byType(InlineSurface), findsNWidgets(2));
  });

  testWidgets('reused_call_id_same_surface_newer_wins', (tester) async {
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([
        renderUi('', 'First', key: 'tool:2:', resultId: '3'),
        renderUi('', 'Second', key: 'tool:5:', resultId: '6'),
      ]),
    );
    expect(find.text('Replaced below'), findsOneWidget);
    expect(find.text('First'), findsNothing);
    expect(find.text('Second'), findsOneWidget);
    // Its errors name the redraw's result entry, not the (empty, repeated) call id.
    expect(
      tester.widget<InlineSurface>(find.byType(InlineSurface)).renderId,
      '6',
    );
  });

  testWidgets('render_ui_error_is_fallback_row', (tester) async {
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([
        toolItem('c1', name: 'render_ui', isError: true, text: 'Bad UI'),
      ]),
    );
    expect(find.byType(InlineSurface), findsNothing);
    expect(find.text('render_ui'), findsOneWidget);
  });

  testWidgets('pin_sends_current_state', (tester) async {
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([renderUi('c1', 'Hi')], conversationId: '7'),
    );
    await tester.enterText(find.byType(TextField), 'Ada');
    await tester.pump();
    await tester.tap(find.text('Pin to Home'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('pinSurface(main, 7)'));
    final input = gateway.pinned.single;
    expect(input.catalogId, basicId);
    expect(jsonDecode(input.dataJson), {'name': 'Ada'});
    final components = (jsonDecode(input.componentsJson) as List)
        .cast<Map<String, Object?>>();
    expect(
      components.map((c) => c['id']),
      containsAll(['root', 'title', 'name']),
    );
    expect(components.firstWhere((c) => c['id'] == 'name')['value'], {
      '@path': '/name',
    });
    expect(find.text('Pinned to Home'), findsOneWidget);
  });

  testWidgets('pin_refused_shows_error', (tester) async {
    final gateway = FakeGateway()
      ..failOn['pinSurface'] = const UiError(
        code: 'invalid',
        message: 'components: Chart is not in the catalog',
      );
    await pumpChat(tester, gateway, conv: conversation([renderUi('c1', 'Hi')]));
    await tester.tap(find.text('Pin to Home'));
    await tester.pumpAndSettle();
    expect(
      find.text('components: Chart is not in the catalog'),
      findsOneWidget,
    );
    expect(find.text('Pinned to Home'), findsNothing);
  });

  testWidgets('pin_button_outside_frame', (tester) async {
    final gateway = FakeGateway();
    await pumpChat(tester, gateway, conv: conversation([renderUi('c1', 'Hi')]));
    final pin = find.text('Pin to Home');
    expect(pin, findsOneWidget);
    expect(
      find.ancestor(of: pin, matching: find.byType(AgentContentFrame)),
      findsNothing,
    );
    expect(
      find.ancestor(
        of: find.text('Hi'),
        matching: find.byType(AgentContentFrame),
      ),
      findsOneWidget,
    );
  });

  testWidgets('inline_surface_state_survives_rows_below', (tester) async {
    final gateway = FakeGateway();
    final item = toolItem(
      'c1',
      name: 'render_ui',
      argsJson: '{"ui":"<a2ui>…</a2ui>"}',
      text: 'Shown: main.',
      detailsJson: jsonEncode({
        'messages': [
          {
            'version': '1.0',
            'createSurface': {
              'surfaceId': 'main',
              'catalogId': basicId,
              'components': [
                {
                  'id': 'root',
                  'component': 'CheckBox',
                  'label': 'Milk',
                  'value': {'@path': '/milk'},
                },
              ],
              'dataModel': {'milk': false},
            },
          },
        ],
        'surfaceIds': ['main'],
        '_pidroid': {'ext': 'a2ui', 'ver': '1.0.0'},
      }),
    );
    await pumpChat(tester, gateway, conv: conversation([item]));
    bool ticked() => tester.widget<Checkbox>(find.byType(Checkbox)).value!;
    expect(ticked(), isFalse);
    await tester.tap(find.byType(Checkbox));
    await tester.pumpAndSettle();
    expect(ticked(), isTrue);
    gateway.liveController.add(live(streaming: 'typing'));
    await tester.pumpAndSettle();
    expect(ticked(), isTrue);
    gateway.conversationController.add(
      conversation([item, userItem('u2', 'more')]),
    );
    await tester.pumpAndSettle();
    expect(ticked(), isTrue);
  });

  testWidgets('surfaces_stay_capped', (tester) async {
    tester.view.physicalSize = const Size(400, 800);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([
        toolItem(
          'c1',
          name: 'render_ui',
          argsJson: '{"ui":"<a2ui>…</a2ui>"}',
          text: 'Shown: main.',
          detailsJson: jsonEncode({
            'messages': [
              {
                'version': '1.0',
                'createSurface': {
                  'surfaceId': 'main',
                  'catalogId': basicId,
                  'components': [
                    {
                      'id': 'root',
                      'component': 'Column',
                      'children': [for (var i = 0; i < 300; i++) 't$i'],
                    },
                    for (var i = 0; i < 300; i++)
                      {'id': 't$i', 'component': 'Text', 'text': 'row $i'},
                  ],
                  'dataModel': {},
                },
              },
            ],
            'surfaceIds': ['main'],
            '_pidroid': {'ext': 'a2ui', 'ver': '1.0.0'},
          }),
        ),
      ]),
    );
    final frame = find.descendant(
      of: find.byType(InlineSurface),
      matching: find.byType(AgentContentFrame),
    );
    expect(frame, findsWidgets);
    expect(tester.getRect(frame.first).height, lessThanOrEqualTo(480));
  });
}
