import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/conversation/inline_surface.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'chat_fixtures.dart';
import 'conversation_test.dart' show pumpChat;
import 'fake_gateway.dart';
import 'home_test.dart' show pumpHome;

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
    'updatedIds': [],
    '_pidroid': {'ext': 'a2ui', 'ver': '1.0.0'},
  }),
);

/// A done render_ui item [callId] (result entry [resultId]) whose details are [messages],
/// creating [surfaceIds] and updating [updatedIds].
UiItem renderCall(
  String callId,
  List<Map<String, Object?>> messages, {
  List<String> surfaceIds = const [],
  List<String> updatedIds = const [],
  String? resultId,
}) => toolItem(
  callId,
  resultId: resultId,
  name: 'render_ui',
  argsJson: '{"ui":"<a2ui>…</a2ui>"}',
  text: 'Shown.',
  detailsJson: jsonEncode({
    'messages': messages,
    'surfaceIds': surfaceIds,
    'updatedIds': updatedIds,
  }),
);

/// `tracker`: a title, a text field bound to `/name`, and the second task's title.
Map<String, Object?> trackerCreate(String title) => {
  'version': '1.0',
  'createSurface': {
    'surfaceId': 'tracker',
    'catalogId': basicId,
    'components': [
      {
        'id': 'root',
        'component': 'Column',
        'children': ['title', 'name', 'second'],
      },
      {'id': 'title', 'component': 'Text', 'text': title},
      {
        'id': 'name',
        'component': 'TextField',
        'label': 'Name',
        'value': {'@path': '/name'},
      },
      {
        'id': 'second',
        'component': 'Text',
        'text': {'@path': '/tasks/1/title'},
      },
    ],
    'dataModel': {
      'name': '',
      'tasks': [
        {'title': 'One', 'done': false},
      ],
    },
  },
};

/// Sets the second task of `tracker` to [title].
Map<String, Object?> addTask(String title) => {
  'version': '1.0',
  'updateDataModel': {
    'surfaceId': 'tracker',
    'path': '/tasks/1',
    'value': {'title': title, 'done': false},
  },
};

const trackerDelete = {
  'version': '1.0',
  'deleteSurface': {'surfaceId': 'tracker'},
};

UiItem createTracker(String callId, {String title = 'Tasks'}) => renderCall(
  callId,
  [trackerCreate(title)],
  surfaceIds: ['tracker'],
  resultId: 'r_$callId',
);

UiItem updateTracker(String callId, String task) => renderCall(
  callId,
  [addTask(task)],
  updatedIds: ['tracker'],
  resultId: 'r_$callId',
);

void main() {
  test('surface_tracks', () {
    final conv = conversation([
      createTracker('c1'),
      userItem('u', 'add one'),
      updateTracker('c2', 'Two'),
      toolItem('c3', name: 'render_ui', isError: true, text: 'bad'),
      renderUi('c4', 'Other'),
    ]);
    final tracks = surfaceTracks(conv);
    expect(tracks.keys, unorderedEquals(['tracker', 'main']));
    final tracker = tracks['tracker']!;
    // Shown at the creating call's row, named in errors by the newest call that touched it.
    expect(tracker.homeKey, 'tool:c1');
    expect(tracker.renderId, 'r_c2');
    expect(tracker.messages, [trackerCreate('Tasks'), addTask('Two')]);
    // Deleted and created again: a new track, at the new row, without the old messages.
    final again = surfaceTracks(
      conversation([
        createTracker('c1'),
        updateTracker('c2', 'Two'),
        renderCall(
          'c3',
          [trackerDelete, trackerCreate('New')],
          surfaceIds: ['tracker'],
          resultId: 'r_c3',
        ),
      ]),
    )['tracker']!;
    expect(again.homeKey, 'tool:c3');
    expect(again.messages, [trackerCreate('New')]);
    // Deleted with no create after it: the delete folds into its track, so the row shows
    // "Removed".
    final removed = surfaceTracks(
      conversation([
        createTracker('c1'),
        renderCall('c2', [trackerDelete], resultId: 'r_c2'),
      ]),
    )['tracker']!;
    expect(removed.homeKey, 'tool:c1');
    expect(removed.renderId, 'r_c2');
    expect(removed.messages, [trackerCreate('Tasks'), trackerDelete]);
  });

  // A script's `tools.render_ui` is a nested call whose result never enters the transcript: the
  // runtime lists what the script drew in its `codemode` result's `renders`, and the chat shows
  // it under the script's row, tracked like a direct call (the owner's bug: nothing showed).
  testWidgets('codemode_renders_show_under_the_script_row', (tester) async {
    final gateway = FakeGateway();
    final script = toolItem(
      's1',
      name: 'codemode',
      text: 'Script completed',
      resultId: 'r_s1',
      detailsJson: jsonEncode({
        'callSummary': '2 tool calls',
        'renders': [
          {
            'messages': [trackerCreate('Tasks')],
            'surfaceIds': ['tracker'],
            'updatedIds': <String>[],
          },
          {
            'messages': [addTask('Two')],
            'surfaceIds': <String>[],
            'updatedIds': ['tracker'],
          },
        ],
      }),
    );
    final conv = conversation([script]);
    final drawn = codemodeRenders(script)!;
    expect(drawn.surfaceIds, ['tracker']);
    expect(drawn.updatedIds, ['tracker']);
    expect(drawn.messages, [trackerCreate('Tasks'), addTask('Two')]);
    final track = surfaceTracks(conv)['tracker']!;
    expect(track.homeKey, 'tool:s1');
    expect(track.renderId, 'r_s1');
    expect(track.messages, [trackerCreate('Tasks'), addTask('Two')]);
    await pumpChat(tester, gateway, conv: conv);
    await tester.pumpAndSettle();
    expect(find.byType(InlineSurface), findsOneWidget);
    expect(find.text('Tasks'), findsOneWidget);
    // A script that drew nothing, or a direct call, is no codemode render.
    expect(codemodeRenders(toolItem('s2', name: 'codemode')), isNull);
    expect(codemodeRenders(createTracker('c1')), isNull);
  });

  // The agent deletes a surface (upstream `onSurfaceDeleted`, a2ui_core 0.12.0
  // `surface_group_model.dart` L36): its row shows a short "Removed" line in place of the
  // frame, with no Pin button. Home's pins are not touched.
  testWidgets('deleted_surface_shows_removed', (tester) async {
    final gateway = FakeGateway();
    final create = createTracker('c1');
    final delete = renderCall('c2', [trackerDelete], resultId: 'r_c2');
    await pumpChat(tester, gateway, conv: conversation([create, delete]));
    final removed = find.descendant(
      of: find.byKey(const ValueKey('tool:c1')),
      matching: find.text('Removed'),
    );
    expect(removed, findsOneWidget);
    expect(find.text('Removed'), findsOneWidget);
    expect(find.text('Tasks'), findsNothing);
    expect(find.text('Pin to Home'), findsNothing);
    expect(find.byType(TextField), findsNothing);
    // PiDroid's own line: outside every agent frame.
    expect(
      find.ancestor(of: removed, matching: find.byType(AgentContentFrame)),
      findsNothing,
    );
    expect(find.text("This surface can't be shown."), findsNothing);
    expect(gateway.calls.where((c) => c.startsWith('unpinSurface')), isEmpty);
    expect(tester.takeException(), isNull);
  });

  testWidgets('live_delete_shows_removed', (tester) async {
    // The delete arrives after the surface showed.
    final live = FakeGateway();
    await pumpChat(tester, live, conv: conversation([createTracker('c3')]));
    expect(find.text('Pin to Home'), findsOneWidget);
    live.conversationController.add(
      conversation([
        createTracker('c3'),
        renderCall('c4', [trackerDelete], resultId: 'r_c4'),
      ]),
    );
    await tester.pumpAndSettle();
    expect(
      find.descendant(
        of: find.byKey(const ValueKey('tool:c3')),
        matching: find.text('Removed'),
      ),
      findsOneWidget,
    );
    expect(find.text('Pin to Home'), findsNothing);
    expect(find.text('Tasks'), findsNothing);
    expect(live.calls.where((c) => c.startsWith('unpinSurface')), isEmpty);
    expect(tester.takeException(), isNull);
  });

  testWidgets('update_applies_in_place', (tester) async {
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([createTracker('c1'), updateTracker('c2', 'Two')]),
    );
    expect(find.byType(InlineSurface), findsOneWidget);
    // At the first row, showing the update.
    expect(
      find.descendant(
        of: find.byKey(const ValueKey('tool:c1')),
        matching: find.text('Two'),
      ),
      findsOneWidget,
    );
    final line = find.text('Updated "tracker" above');
    expect(line, findsOneWidget);
    expect(
      find.descendant(
        of: find.byKey(const ValueKey('tool:c2')),
        matching: line,
      ),
      findsOneWidget,
    );
    // The line holds an agent-written id: inside the agent's frame.
    expect(
      find.ancestor(of: line, matching: find.byType(AgentContentFrame)),
      findsOneWidget,
    );
    // Its errors name the newest call that touched it.
    expect(
      tester.widget<InlineSurface>(find.byType(InlineSurface)).renderId,
      'r_c2',
    );
  });

  testWidgets('appended_update_keeps_user_input', (tester) async {
    final gateway = FakeGateway();
    final create = createTracker('c1');
    await pumpChat(tester, gateway, conv: conversation([create]));
    await tester.enterText(find.byType(TextField), 'Ada');
    await tester.pump();
    gateway.conversationController.add(
      conversation([create, updateTracker('c2', 'Two')]),
    );
    await tester.pumpAndSettle();
    expect(find.text('Two'), findsOneWidget);
    expect(
      tester.widget<TextField>(find.byType(TextField)).controller!.text,
      'Ada',
    );
    // A later update to another path keeps it too.
    gateway.conversationController.add(
      conversation([
        create,
        updateTracker('c2', 'Two'),
        updateTracker('c3', 'Three'),
      ]),
    );
    await tester.pumpAndSettle();
    expect(find.text('Three'), findsOneWidget);
    expect(
      tester.widget<TextField>(find.byType(TextField)).controller!.text,
      'Ada',
    );
  });

  testWidgets('update_without_loaded_creator_shows_line', (tester) async {
    // The creating call is older than "Show older messages": the update has no surface to fold into.
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([updateTracker('c2', 'Two')]),
    );
    expect(find.byType(InlineSurface), findsNothing);
    expect(find.text('Updated "tracker" above'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });

  testWidgets('recreated_surface_marks_old_replaced', (tester) async {
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([
        createTracker('c1', title: 'Old'),
        renderCall(
          'c2',
          [trackerDelete, trackerCreate('New')],
          surfaceIds: ['tracker'],
          resultId: 'r_c2',
        ),
        updateTracker('c3', 'Two'),
      ]),
    );
    expect(find.byType(InlineSurface), findsOneWidget);
    expect(find.text('Old'), findsNothing);
    expect(
      find.descendant(
        of: find.byKey(const ValueKey('tool:c1')),
        matching: find.text('Replaced below'),
      ),
      findsOneWidget,
    );
    // The update after the new create goes to the new surface.
    expect(
      find.descendant(
        of: find.byKey(const ValueKey('tool:c2')),
        matching: find.text('Two'),
      ),
      findsOneWidget,
    );
    expect(find.text('Updated "tracker" above'), findsOneWidget);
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
    // The snackbar and the row's footer.
    expect(find.text('Pinned to Home'), findsNWidgets(2));
  });

  testWidgets('pin_after_dropping_a_component_renders_on_home', (tester) async {
    Map<String, Object?> text(String id, String value) => {
      'id': id,
      'component': 'Text',
      'text': value,
    };
    Map<String, Object?> column(List<String> children) => {
      'id': 'root',
      'component': 'Column',
      'children': children,
    };
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([
        renderCall(
          'c1',
          [
            {
              'version': '1.0',
              'createSurface': {
                'surfaceId': 'main',
                'catalogId': basicId,
                'components': [
                  column(['a', 'b']),
                  text('a', 'Kept'),
                  text('b', 'Dropped'),
                ],
              },
            },
          ],
          surfaceIds: ['main'],
        ),
        renderCall(
          'c2',
          [
            {
              'version': '1.0',
              'updateComponents': {
                'surfaceId': 'main',
                'components': [
                  column(['a']),
                ],
              },
            },
          ],
          updatedIds: ['main'],
        ),
      ], conversationId: '7'),
    );
    await tester.tap(find.text('Pin to Home'));
    await tester.pumpAndSettle();
    final input = gateway.pinned.single;

    await pumpHome(tester, FakeGateway(), [
      UiSurface(
        id: 'srf_1',
        catalogId: input.catalogId,
        componentsJson: input.componentsJson,
        dataJson: input.dataJson,
        surfaceKey: input.surfaceKey,
        conversationId: input.conversationId,
      ),
    ]);
    expect(find.text("This surface can't be shown."), findsNothing);
    expect(find.text('Kept'), findsOneWidget);
    expect(find.text('Dropped'), findsNothing);
  });

  UiSurface homePin({String key = 'main', String? conversationId = '7'}) =>
      UiSurface(
        id: 'srf_1',
        catalogId: basicId,
        componentsJson: '[]',
        dataJson: '{}',
        surfaceKey: key,
        conversationId: conversationId,
      );

  Finder pinnedButton() => find.ancestor(
    of: find.text('Pinned to Home'),
    matching: find.byType(TextButton),
  );

  testWidgets('pin_state_not_pinned', (tester) async {
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([renderUi('c1', 'Hi')], conversationId: '7'),
    );
    gateway.homeController.add([
      homePin(key: 'other'),
      homePin(conversationId: '8'),
    ]);
    await tester.pump();
    expect(find.text('Pin to Home'), findsOneWidget);
    expect(find.text('Pinned to Home'), findsNothing);
  });

  testWidgets('pin_state_pinned_at_load_is_disabled', (tester) async {
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([renderUi('c1', 'Hi')], conversationId: '7'),
    );
    gateway.homeController.add([homePin()]);
    await tester.pump();
    expect(find.text('Pin to Home'), findsNothing);
    expect(find.text('Pinned to Home'), findsOneWidget);
    expect(find.byIcon(Icons.push_pin), findsOneWidget);
    expect(tester.widget<TextButton>(pinnedButton()).onPressed, isNull);
  });

  testWidgets('pin_state_flips_on_pin_and_back_on_unpin', (tester) async {
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([renderUi('c1', 'Hi')], conversationId: '7'),
    );
    gateway.homeController.add([]);
    await tester.pump();
    await tester.tap(find.text('Pin to Home'));
    await tester.pumpAndSettle();
    expect(find.text('Pin to Home'), findsNothing);
    expect(tester.widget<TextButton>(pinnedButton()).onPressed, isNull);
    // Home confirms the pin, then the user unpins it there.
    gateway.homeController.add([homePin()]);
    await tester.pump();
    expect(find.byIcon(Icons.push_pin), findsOneWidget);
    gateway.homeController.add([]);
    await tester.pump();
    expect(find.text('Pin to Home'), findsOneWidget);
    expect(find.byIcon(Icons.push_pin_outlined), findsOneWidget);
  });

  testWidgets('pin_state_removed_surface_has_no_footer', (tester) async {
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([
        createTracker('c1'),
        renderCall('c2', [trackerDelete], updatedIds: ['tracker']),
      ], conversationId: '7'),
    );
    gateway.homeController.add([homePin(key: 'tracker')]);
    await tester.pump();
    expect(find.text('Pinned to Home'), findsNothing);
    expect(find.text('Pin to Home'), findsNothing);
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
        'updatedIds': [],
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
            'updatedIds': [],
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
