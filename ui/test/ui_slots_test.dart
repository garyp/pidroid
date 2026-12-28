import 'dart:convert';

import 'package:flutter/rendering.dart' show RenderParagraph;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/app_catalog.dart';
import 'package:pidroid/charts/charts_catalog.dart';
import 'package:pidroid/composer.dart';
import 'package:pidroid/conversation/ui_slots.dart';
import 'package:pidroid/shell.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'chat_fixtures.dart';
import 'drawer_helpers.dart';
import 'fake_gateway.dart';
import 'surfaces.dart';

/// A slot surface of one `Text` showing [text] (a literal or a `{'@path': …}` binding).
UiSlotSurface textSurface(
  String slot,
  String key,
  Object text, {
  String catalogId = pidroidAppCatalogId,
  String ext = 'ext',
}) => UiSlotSurface(
  slot: slot,
  ext: ext,
  key: key,
  catalogId: catalogId,
  componentsJson: jsonEncode([
    {'id': 'root', 'component': 'Text', 'text': text},
  ]),
  dataJson: '{}',
);

UiSlots slotsOf({
  List<UiSlotSurface> status = const [],
  UiSlotSurface? statusLine,
  List<UiSlotSurface> above = const [],
  List<UiSlotSurface> below = const [],
  UiCustomInput? customInput,
  List<String> liveRuns = const [],
  List<String> askingTasks = const [],
}) => UiSlots(
  conversationId: '1',
  status: status,
  statusLine: statusLine,
  aboveComposer: above,
  belowComposer: below,
  customInput: customInput,
  liveRuns: liveRuns,
  askingTasks: askingTasks,
);

/// Run 7's first dialog: a title and one `Green` button whose action is `select`.
UiCustomInput greenDialog() => UiCustomInput(
  asker: 'asker',
  fromTool: false,
  runId: '7',
  ext: 'asker',
  n: 1,
  catalogId: 'https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json',
  componentsJson: jsonEncode([
    {
      'id': 'root',
      'component': 'Button',
      'child': 'label',
      'action': {
        'event': {
          'name': 'select',
          'context': {'index': 1},
        },
      },
    },
    {'id': 'label', 'component': 'Text', 'text': 'Green'},
  ]),
  dataJson: '{}',
  title: 'Colour',
);

/// The app on Chat, showing conversation `1`.
Future<FakeGateway> onChat(WidgetTester tester) async {
  final gateway = FakeGateway()
    ..current = const UiStatus(status: 'running', service: true);
  await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
  await goTo(tester, 'Chat');
  gateway.conversationController.add(conversation([]));
  await tester.pump();
  return gateway;
}

Widget host(Widget child, {FakeGateway? gateway}) => withSurfaceServices(
  gateway: gateway,
  MaterialApp(home: Scaffold(body: child)),
);

void main() {
  test('app_data_status_line_parts', () {
    Map<String, Object?> conv(Map<String, Object?> d) =>
        d['conversation']! as Map<String, Object?>;
    final none = conv(
      appData(null, conversationId: '1', busy: false, loaded: true),
    );
    expect(none['folderPrefix'], '');
    expect(none['statsSuffix'], '');
    expect(none['modelLabel'], 'Choose model');
    final loading = conv(
      appData(null, conversationId: '1', busy: false, loaded: false),
    );
    expect(loading['modelLabel'], 'Loading model…');
    expect(loading['statusSpoken'], 'Loading model…');
    final some = conv(
      appData(
        chatAgent(folder: '/files/repos/pidroid'),
        conversationId: '1',
        busy: false,
        loaded: true,
      ),
    );
    expect(some['folderPrefix'], 'pidroid · ');
    expect(some['statsSuffix'], ' · thinking off · 1%');
    expect(
      some['statusSpoken'],
      'Anthropic, folder pidroid, Claude Haiku 5.5, thinking off, '
      '12.3k of 1M context tokens used',
    );
    expect(
      conv(
        appData(chatAgent(), conversationId: '1', busy: false, loaded: true),
      )['folderPrefix'],
      '',
    );
  });

  test('app_data_leaves_out_the_conversations_own_folder', () {
    const folder = '/workspace/conversations/2026-12-27-14';
    Map<String, Object?> of(String id, String folder) =>
        appData(
              chatAgent(folder: folder),
              conversationId: id,
              busy: false,
              loaded: true,
            )['conversation']!
            as Map<String, Object?>;
    final own = of('14', folder);
    expect(own['folder'], folder);
    expect(own['folderName'], '');
    expect(own['folderPrefix'], '');
    expect(own['statusSpoken'], isNot(contains('folder')));
    // Another conversation's folder, one inside its own and one the user made are named.
    expect(of('4', folder)['folderPrefix'], '2026-12-27-14 · ');
    expect(of('14', '$folder/sub')['folderPrefix'], 'sub · ');
    expect(
      of('14', '/workspace/conversations/notes-14')['folderPrefix'],
      'notes-14 · ',
    );
  });

  test('app_data_context_percentage', () {
    String suffix(int? tokens, int? window) {
      final data = appData(
        chatAgent(
          thinkingLevel: 'low',
          contextTokens: tokens,
          contextWindow: window,
        ),
        conversationId: '1',
        busy: false,
        loaded: true,
      );
      return (data['conversation']! as Map)['statsSuffix'] as String;
    }

    expect(suffix(22, 1000000), ' · low · <1%');
    expect(suffix(0, 1000000), ' · low · 0%');
    expect(suffix(150000, 200000), ' · low · 75%');
    expect(suffix(null, 200000), ' · low');
    expect(suffix(12345, null), ' · low · 12.3k');
  });

  testWidgets('status_row_is_one_line_that_scrolls_sideways', (tester) async {
    tester.view.physicalSize = const Size(360, 800);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    const name =
        'A model with a really very long name that cannot fit on screen';
    for (final scale in [1.0, 2.0]) {
      await tester.pumpWidget(
        host(
          MediaQuery(
            data: MediaQueryData(
              size: const Size(360, 800),
              textScaler: TextScaler.linear(scale),
            ),
            child: UiSlotRow(
              conversationId: '1',
              slots: slotsOf(
                status: [
                  UiSlotSurface(
                    slot: 'status',
                    ext: 'status-line',
                    key: 'model',
                    catalogId: pidroidAppCatalogId,
                    componentsJson: statusSegment,
                    dataJson: '{}',
                  ),
                  textSurface('status', 'b', 'Beta'),
                ],
              ),
              live: live(
                agent: chatAgent(modelName: name, thinkingLevel: 'low'),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      final line = find.textContaining(name);
      // One line of caption text, however long.
      expect(tester.getSize(line).height, lessThan(24 * scale));
      expect(tester.getSize(line).width, greaterThan(360));
      // One touch target high, plus the row's thin margin and border.
      expect(
        tester.getSize(find.byType(UiSlotRow)).height,
        lessThanOrEqualTo(48 * scale + 8),
      );
      final before = tester.getTopLeft(line).dx;
      await tester.drag(find.byType(UiSlotRow), const Offset(-200, 0));
      await tester.pumpAndSettle();
      expect(tester.getTopLeft(line).dx, lessThan(before));
      // The next segment keeps its place after this one.
      expect(find.text('Beta'), findsOneWidget);
      await tester.pumpWidget(const SizedBox());
    }
  });

  testWidgets('a_short_status_row_starts_at_the_leading_edge', (tester) async {
    await tester.pumpWidget(
      host(
        SizedBox(
          width: 600,
          child: Column(
            children: [
              UiSlotRow(
                conversationId: '1',
                slots: slotsOf(status: [textSurface('status', 'a', 'Alpha')]),
              ),
            ],
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(tester.getTopLeft(find.byType(AgentContentFrame)).dx, 12);
  });

  testWidgets('status_row_takes_a_wide_extension_surface', (tester) async {
    final wide = UiSlotSurface(
      slot: 'statusLine',
      ext: 'ext',
      key: 'line',
      catalogId: pidroidAppCatalogId,
      componentsJson: jsonEncode([
        {
          'id': 'root',
          'component': 'Column',
          'align': 'stretch',
          'children': ['row', 'rule'],
        },
        {
          'id': 'row',
          'component': 'Row',
          'children': ['a', 'b'],
        },
        {'id': 'a', 'component': 'Text', 'text': 'Left', 'weight': 1},
        {'id': 'b', 'component': 'Text', 'text': 'Right', 'weight': 1},
        {'id': 'rule', 'component': 'Divider'},
      ]),
      dataJson: '{}',
    );
    await tester.pumpWidget(
      host(
        UiSlotRow(
          conversationId: '1',
          slots: slotsOf(statusLine: wide),
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
    expect(find.text('Left'), findsOneWidget);
    expect(find.text('Right'), findsOneWidget);
  });

  testWidgets('status_row_takes_stretching_extension_widgets', (tester) async {
    UiSlotSurface surface(String key, List<Map<String, Object?>> parts) =>
        UiSlotSurface(
          slot: 'status',
          ext: 'ext',
          key: key,
          catalogId: pidroidAppCatalogId,
          componentsJson: jsonEncode(parts),
          dataJson: '{}',
        );
    await tester.pumpWidget(
      host(
        UiSlotRow(
          conversationId: '1',
          slots: slotsOf(
            status: [
              surface('modal', [
                {
                  'id': 'root',
                  'component': 'Modal',
                  'trigger': 'open',
                  'content': 'body',
                },
                {
                  'id': 'open',
                  'component': 'Button',
                  'child': 'label',
                  'action': {
                    'event': {'name': 'noop'},
                  },
                },
                {'id': 'label', 'component': 'Text', 'text': 'Open'},
                {'id': 'body', 'component': 'Text', 'text': 'Inside'},
              ]),
              surface('chart', [
                {
                  '@catalogId': chartsCatalogId,
                  'id': 'root',
                  'component': 'Chart',
                  'kind': 'bar',
                  'description': 'two bars',
                  'series': [
                    {
                      'label': 'y',
                      'points': [
                        {'x': 'a', 'y': 1},
                        {'x': 'b', 'y': 2},
                      ],
                    },
                  ],
                },
              ]),
            ],
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
    await tester.tap(find.text('Open'));
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
    expect(find.text('Inside'), findsOneWidget);
  });

  testWidgets('status_row_reads_in_full_to_a_screen_reader', (tester) async {
    final semantics = tester.ensureSemantics();
    final gateway = FakeGateway();
    await tester.pumpWidget(
      host(
        gateway: gateway,
        UiSlotRow(
          conversationId: '1',
          slots: slotsOf(
            status: [
              UiSlotSurface(
                slot: 'status',
                ext: 'status-line',
                key: 'model',
                catalogId: pidroidAppCatalogId,
                componentsJson: statusSegment,
                dataJson: '{}',
              ),
            ],
          ),
          live: live(agent: chatAgent(thinkingLevel: 'low')),
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(
      find.bySemanticsLabel(RegExp('thinking low, 12.3k of 1M context tokens')),
      findsOneWidget,
    );
    expect(find.bySemanticsLabel(RegExp(r'· low ·')), findsNothing);
    semantics.dispose();
  });

  testWidgets('status_segments_render_side_by_side', (tester) async {
    await tester.pumpWidget(
      host(
        UiSlotRow(
          conversationId: '1',
          slots: slotsOf(
            status: [
              textSurface('status', 'a', 'Alpha'),
              textSurface('status', 'b', 'Beta'),
            ],
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    final a = tester.getTopLeft(find.text('Alpha'));
    final b = tester.getTopLeft(find.text('Beta'));
    expect(b.dx, greaterThan(a.dx));
    expect(b.dy, a.dy);
    expect(find.byType(AgentContentFrame), findsNWidgets(2));
  });

  testWidgets('status_line_replaces_segments', (tester) async {
    await tester.pumpWidget(
      host(
        UiSlotRow(
          conversationId: '1',
          slots: slotsOf(
            status: [textSurface('status', 'a', 'Alpha')],
            statusLine: textSurface('statusLine', 'line', 'Whole line'),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('Whole line'), findsOneWidget);
    expect(find.text('Alpha'), findsNothing);
  });

  testWidgets('empty_status_takes_no_height', (tester) async {
    await tester.pumpWidget(
      host(UiSlotRow(conversationId: '1', slots: slotsOf())),
    );
    expect(tester.getSize(find.byType(UiSlotRow)).height, 0);
    expect(UiSlotRow.hasContent(slotsOf()), isFalse);
  });

  testWidgets('widget_is_capped_at_160dp', (tester) async {
    final tall = UiSlotSurface(
      slot: 'aboveComposer',
      ext: 'ext',
      key: 'tall',
      catalogId: pidroidAppCatalogId,
      componentsJson: jsonEncode([
        {
          'id': 'root',
          'component': 'Column',
          'children': [for (var i = 0; i < 30; i++) 't$i'],
        },
        for (var i = 0; i < 30; i++)
          {'id': 't$i', 'component': 'Text', 'text': 'Line $i'},
      ]),
      dataJson: '{}',
    );
    await tester.pumpWidget(
      host(UiSlotStack(conversationId: '1', surfaces: [tall])),
    );
    await tester.pumpAndSettle();
    expect(
      tester.getSize(find.byType(AgentContentFrame)).height,
      lessThanOrEqualTo(160),
    );
  });

  testWidgets('stack_scrolls_beyond_40_percent_of_the_screen', (tester) async {
    tester.view
      ..physicalSize = const Size(800, 600)
      ..devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(
      host(
        UiSlotStack(
          conversationId: '1',
          surfaces: [
            for (var i = 0; i < 6; i++)
              textSurface('aboveComposer', 'w$i', 'W$i'),
          ],
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(tester.getSize(find.byType(UiSlotStack)).height, 240);
  });

  testWidgets('widgets_show_only_on_their_conversation_tab', (tester) async {
    final gateway = FakeGateway()
      ..current = const UiStatus(status: 'running', service: true);
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await goTo(tester, 'Chat');
    gateway.conversationController.add(conversation([]));
    await tester.pump();
    gateway.emitSlots(
      slotsOf(
        above: [textSurface('aboveComposer', 'up', 'Up widget')],
        below: [textSurface('belowComposer', 'down', 'Down widget')],
      ),
    );
    await tester.pumpAndSettle();
    final composer = tester.getTopLeft(find.byType(TextField).first).dy;
    expect(tester.getTopLeft(find.text('Up widget')).dy, lessThan(composer));
    expect(
      tester.getTopLeft(find.text('Down widget')).dy,
      greaterThan(composer),
    );
    await goTo(tester, 'Home');
    expect(find.text('Up widget'), findsNothing);
    expect(find.text('Down widget'), findsNothing);
  });

  testWidgets('no_conversation_watches_no_slots', (tester) async {
    final gateway = FakeGateway();
    await tester.pumpWidget(
      host(
        gateway: gateway,
        UiSlotsBuilder(
          gateway: gateway,
          conversationId: '',
          builder: (context, slots, live) => Text('slots: $slots'),
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('slots: null'), findsOneWidget);
  });

  testWidgets('app_data_binding_updates_without_a_slot_push', (tester) async {
    final gateway = FakeGateway();
    await tester.pumpWidget(
      host(
        gateway: gateway,
        UiSlotsBuilder(
          gateway: gateway,
          conversationId: '1',
          builder: (context, slots, live) =>
              UiSlotRow(conversationId: '1', slots: slots, live: live),
        ),
      ),
    );
    gateway.emitSlots(
      slotsOf(
        status: [
          textSurface('status', 'm', {'@path': '/app/conversation/modelLabel'}),
          textSurface('status', 'c', {
            '@path': '/app/conversation/contextText',
          }),
          textSurface('status', 'f', {'@path': '/app/conversation/folderName'}),
        ],
      ),
    );
    gateway.liveController.add(
      live(
        agent: chatAgent(modelName: 'Haiku', folder: '/files/repos/pidroid'),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('Haiku'), findsOneWidget);
    expect(find.text('12.3k / 1M'), findsOneWidget);
    expect(find.text('pidroid'), findsOneWidget);
    gateway.liveController.add(
      live(
        agent: chatAgent(
          modelName: 'Sonnet',
          contextTokens: null,
          contextWindow: 200000,
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('Sonnet'), findsOneWidget);
    expect(find.text('Haiku'), findsNothing);
    expect(find.text('– / 200k'), findsOneWidget);
  });

  testWidgets('openModelPicker_opens_picker_on_tap', (tester) async {
    final gateway = FakeGateway()..modelsResult = [];
    final button = UiSlotSurface(
      slot: 'status',
      ext: 'ext',
      key: 'model',
      catalogId: pidroidAppCatalogId,
      componentsJson: jsonEncode([
        {
          'id': 'root',
          'component': 'Button',
          'child': 'label',
          'action': {
            'functionCall': {'@call': 'openModelPicker', 'args': {}},
          },
        },
        {'id': 'label', 'component': 'Text', 'text': 'Pick'},
      ]),
      dataJson: '{}',
    );
    await tester.pumpWidget(
      host(
        gateway: gateway,
        UiSlotRow(
          conversationId: '1',
          slots: slotsOf(status: [button]),
        ),
      ),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.text('Pick'));
    await tester.pumpAndSettle();
    expect(find.byType(BottomSheet), findsOneWidget);
    expect(gateway.uiMessages, isEmpty);
    expect(gateway.calls.where((c) => c.startsWith('sendUiMessage')), isEmpty);
  });

  testWidgets('slot_tap_sends_under_the_slot_surface_key', (tester) async {
    final gateway = FakeGateway();
    final button = UiSlotSurface(
      slot: 'aboveComposer',
      ext: 'ext',
      key: 'go',
      catalogId: pidroidAppCatalogId,
      componentsJson: jsonEncode([
        {
          'id': 'root',
          'component': 'Button',
          'child': 'label',
          'action': {
            'event': {'name': 'go'},
          },
        },
        {'id': 'label', 'component': 'Text', 'text': 'Go'},
      ]),
      dataJson: '{}',
    );
    await tester.pumpWidget(
      host(
        gateway: gateway,
        UiSlotStack(conversationId: '1', surfaces: [button]),
      ),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.text('Go'));
    await tester.pumpAndSettle();
    expect(gateway.uiMessages.single.surfaceKey, 'slot:aboveComposer:ext:go');
    expect(gateway.uiMessages.single.conversationId, '1');
  });

  testWidgets('basic_catalog_id_is_accepted', (tester) async {
    await tester.pumpWidget(
      host(
        UiSlotStack(
          conversationId: '1',
          surfaces: [
            textSurface(
              'aboveComposer',
              'b',
              'Basic text',
              catalogId: 'https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json',
            ),
          ],
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('Basic text'), findsOneWidget);
  });

  testWidgets('custom_input_replaces_composer', (tester) async {
    final gateway = await onChat(tester);
    expect(find.byType(Composer), findsOneWidget);
    gateway.emitSlots(slotsOf(customInput: greenDialog()));
    await tester.pumpAndSettle();
    expect(find.byType(Composer), findsNothing);
    expect(find.text('Colour'), findsOneWidget);
    // It names the extension that asks.
    expect(find.textContaining('asker'), findsOneWidget);
    await tester.tap(find.text('Green'));
    await tester.pumpAndSettle();
    final sent = gateway.uiMessages.single;
    expect(sent.surfaceKey, 'custom:7:1');
    expect(sent.conversationId, '1');
    // Only on its conversation's Chat tab: Home has the composer.
    await goTo(tester, 'Home');
    expect(find.byType(Composer), findsOneWidget);
    expect(find.text('Green'), findsNothing);
    await goTo(tester, 'Chat');
    expect(find.text('Green'), findsOneWidget);
    // Answered: Rust's next push has none, and the composer is back.
    gateway.emitSlots(slotsOf());
    await tester.pumpAndSettle();
    expect(find.byType(Composer), findsOneWidget);
    expect(find.text('Colour'), findsNothing);
  });

  testWidgets('back_cancels_custom_input', (tester) async {
    final gateway = await onChat(tester);
    gateway.emitSlots(slotsOf(customInput: greenDialog()));
    await tester.pumpAndSettle();
    expect(await tester.binding.handlePopRoute(), isTrue);
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('answerCustomInput(7, 1, null)'));
    // Back answered the dialog; it did not leave Chat.
    expect(find.text('Green'), findsOneWidget);
    expect(gateway.uiMessages, isEmpty);
    // The close button cancels too.
    gateway.calls.clear();
    await tester.tap(find.byTooltip('Cancel'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['answerCustomInput(7, 1, null)']);
  });

  testWidgets('back_leaves_a_tool_question_waiting', (tester) async {
    final gateway = await onChat(tester);
    final dialog = greenDialog();
    gateway.emitSlots(
      slotsOf(
        customInput: UiCustomInput(
          runId: dialog.runId,
          ext: dialog.ext,
          asker: dialog.asker,
          fromTool: true,
          n: dialog.n,
          catalogId: dialog.catalogId,
          componentsJson: dialog.componentsJson,
          dataJson: dialog.dataJson,
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(await tester.binding.handlePopRoute(), isTrue);
    await tester.pumpAndSettle();
    expect(gateway.calls, isNot(contains('answerCustomInput(7, 1, null)')));
    // Back left Chat for Home, as with no dialog.
    expect(find.text('Green'), findsNothing);
  });

  testWidgets('a_waiting_question_shows_over_its_folded_run', (tester) async {
    final gateway = await onChat(tester);
    gateway.conversationController.add(
      conversation([
        userItem('u1', 'go'),
        toolItem('c1'),
        toolItem('c2', name: 'ask_user', done: false),
      ]),
    );
    gateway.liveController.add(
      live(
        slots: [slot('c2', taskId: '7', name: 'ask_user', status: 'sleeping')],
      ),
    );
    final dialog = greenDialog();
    gateway.emitSlots(
      slotsOf(
        askingTasks: [dialog.runId],
        customInput: UiCustomInput(
          runId: dialog.runId,
          ext: dialog.ext,
          asker: dialog.asker,
          fromTool: true,
          n: dialog.n,
          catalogId: dialog.catalogId,
          componentsJson: dialog.componentsJson,
          dataJson: dialog.dataJson,
        ),
      ),
    );
    await tester.pump();
    await tester.pump(const Duration(seconds: 1));
    // The question is not part of the feed: it takes the composer's place, with the run
    // folded above it.
    expect(find.text('Green'), findsOneWidget);
    expect(find.byType(Composer), findsNothing);
    expect(find.byTooltip('Show steps'), findsOneWidget);
    expect(find.text('2 steps · waiting for you'), findsOneWidget);
    expect(find.text('ask_user'), findsNothing);
  });

  // Spec §5.6: Stop cancels the conversation's runs, so it is there while one is live, beside
  // Send with no send running.
  testWidgets('stop_shows_while_a_run_is_live', (tester) async {
    final gateway = await onChat(tester);
    expect(find.byTooltip('Stop'), findsNothing);
    gateway.emitSlots(slotsOf(liveRuns: ['7']));
    await tester.pumpAndSettle();
    expect(find.byTooltip('Stop'), findsOneWidget);
    expect(find.byTooltip('Send'), findsOneWidget);
    await tester.tap(find.byTooltip('Stop'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('stopTurn(1)'));
    gateway.emitSlots(slotsOf());
    await tester.pumpAndSettle();
    expect(find.byTooltip('Stop'), findsNothing);
  });

  // The dialog hides the composer, and its Stop with it: the dialog's header offers Stop.
  testWidgets('dialog_offers_stop', (tester) async {
    final gateway = await onChat(tester);
    gateway.emitSlots(slotsOf(customInput: greenDialog(), liveRuns: ['7']));
    await tester.pumpAndSettle();
    expect(find.byType(Composer), findsNothing);
    expect(find.byTooltip('Stop'), findsOneWidget);
    await tester.tap(find.byTooltip('Stop'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('stopTurn(1)'));
    // Stop is not a cancel: the dialog's answer is left to Rust's stop.
    expect(gateway.calls, isNot(contains('answerCustomInput(7, 1, null)')));
  });

  testWidgets('long_dialog_scrolls_within_its_cap', (tester) async {
    tester.view
      ..physicalSize = const Size(800, 600)
      ..devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final gateway = await onChat(tester);
    gateway.emitSlots(slotsOf(customInput: longSelect(40)));
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
    expect(
      tester.getSize(find.byType(UiCustomInputView)).height,
      lessThanOrEqualTo(600 * customInputMaxFraction),
    );
    // The chat above keeps its room.
    expect(tester.getSize(find.byType(IndexedStack)).height, greaterThan(100));
    // The last option scrolls into view inside the frame and answers.
    await tester.scrollUntilVisible(
      find.text('Option 39'),
      100,
      scrollable: find
          .descendant(
            of: find.byType(UiCustomInputView),
            matching: find.byType(Scrollable),
          )
          .first,
    );
    await tester.tap(find.text('Option 39'));
    await tester.pumpAndSettle();
    expect(gateway.uiMessages.single.surfaceKey, 'custom:7:1');
  });

  testWidgets('dialog_cap_leaves_room_above_the_keyboard', (tester) async {
    tester.view
      ..physicalSize = const Size(800, 900)
      ..devicePixelRatio = 1
      ..viewInsets = const FakeViewPadding(bottom: 350);
    addTearDown(tester.view.reset);
    final gateway = await onChat(tester);
    gateway.emitSlots(slotsOf(customInput: longSelect(40)));
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
    expect(
      tester.getSize(find.byType(UiCustomInputView)).height,
      lessThanOrEqualTo((900 - 350) * customInputMaxFraction),
    );
    expect(tester.getSize(find.byType(IndexedStack)).height, greaterThan(0));
  });

  testWidgets('dialog_shrinks_when_the_keyboard_opens_after_it', (
    tester,
  ) async {
    tester.view
      ..physicalSize = const Size(800, 900)
      ..devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final gateway = await onChat(tester);
    gateway.emitSlots(slotsOf(customInput: longSelect(40)));
    await tester.pumpAndSettle();
    expect(
      tester.getSize(find.byType(UiCustomInputView)).height,
      greaterThan((900 - 350) * customInputMaxFraction),
    );
    tester.view.viewInsets = const FakeViewPadding(bottom: 350);
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
    expect(
      tester.getSize(find.byType(UiCustomInputView)).height,
      lessThanOrEqualTo((900 - 350) * customInputMaxFraction),
    );
    expect(tester.getSize(find.byType(IndexedStack)).height, greaterThan(0));
  });

  testWidgets('a_long_asker_is_shown_whole', (tester) async {
    tester.view
      ..physicalSize = const Size(320, 800)
      ..devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final gateway = await onChat(tester);
    final dialog = greenDialog();
    const asker = 'Assistant (a-rather-long-weather-forecast-helper extension)';
    gateway.emitSlots(
      slotsOf(
        customInput: UiCustomInput(
          asker: asker,
          fromTool: true,
          runId: dialog.runId,
          ext: dialog.ext,
          n: dialog.n,
          catalogId: dialog.catalogId,
          componentsJson: dialog.componentsJson,
          dataJson: dialog.dataJson,
        ),
      ),
    );
    await tester.pumpAndSettle();
    final header = tester.renderObject<RenderParagraph>(
      find.text('$asker asks'),
    );
    expect(header.didExceedMaxLines, isFalse);
    expect(header.overflow, isNot(TextOverflow.ellipsis));
  });

  testWidgets('a_header_taller_than_the_cap_scrolls_with_the_dialog', (
    tester,
  ) async {
    tester.view
      ..physicalSize = const Size(320, 640)
      ..devicePixelRatio = 1;
    tester.platformDispatcher.textScaleFactorTestValue = 2;
    addTearDown(tester.view.reset);
    addTearDown(tester.platformDispatcher.clearTextScaleFactorTestValue);
    final gateway = await onChat(tester);
    final dialog = greenDialog();
    final asker = 'Assistant (${'w' * 64} extension)';
    gateway.emitSlots(
      slotsOf(
        customInput: UiCustomInput(
          asker: asker,
          fromTool: true,
          runId: dialog.runId,
          ext: dialog.ext,
          n: dialog.n,
          catalogId: dialog.catalogId,
          componentsJson: dialog.componentsJson,
          dataJson: dialog.dataJson,
        ),
      ),
    );
    await tester.pumpAndSettle();
    tester.view.viewInsets = const FakeViewPadding(bottom: 260);
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
    // The question can be scrolled into view and answered.
    await tester.ensureVisible(find.text('Green'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Green'));
    await tester.pumpAndSettle();
    expect(gateway.uiMessages.single.surfaceKey, 'custom:7:1');
  });

  // What the user typed and the focus stay as the keyboard opens and closes, also where that
  // takes the dialog across the point where it scrolls whole instead of keeping its header.
  for (final (name, size, scale, keyboard, crosses) in [
    ('portrait_1_3x', const Size(360, 640), 1.3, 300.0, true),
    ('portrait_2x', const Size(360, 800), 2.0, 300.0, true),
    ('landscape', const Size(740, 412), 1.0, 200.0, true),
    ('tall_screen', const Size(400, 1000), 1.0, 300.0, false),
  ]) {
    testWidgets('typing_survives_the_keyboard_$name', (tester) async {
      tester.view
        ..physicalSize = size
        ..devicePixelRatio = 1;
      tester.platformDispatcher.textScaleFactorTestValue = scale;
      addTearDown(tester.view.reset);
      addTearDown(tester.platformDispatcher.clearTextScaleFactorTestValue);
      final gateway = await onChat(tester);
      final surface = fixtureSurface('ask-user');
      const asker =
          'Assistant (a-rather-long-weather-forecast-helper extension)';
      gateway.emitSlots(
        slotsOf(
          customInput: UiCustomInput(
            asker: asker,
            fromTool: true,
            runId: '7',
            ext: 'weather',
            n: 1,
            catalogId: surface.catalogId,
            componentsJson: surface.componentsJson,
            dataJson: surface.dataJson,
          ),
        ),
      );
      await tester.pumpAndSettle();
      final field = find.descendant(
        of: find.byType(UiCustomInputView),
        matching: find.byType(TextField),
      );
      bool headerScrolls() => find
          .ancestor(
            of: find.text('$asker asks'),
            matching: find.byType(SingleChildScrollView),
          )
          .evaluate()
          .isNotEmpty;
      EditableText editable() => tester.widget<EditableText>(
        find.descendant(of: field, matching: find.byType(EditableText)),
      );
      void expectTypedAndFocused() {
        expect(editable().controller.text, 'blue');
        expect(editable().focusNode.hasFocus, isTrue);
        expect(tester.testTextInput.isVisible, isTrue);
      }

      expect(headerScrolls(), isFalse);
      await tester.ensureVisible(field);
      await tester.pumpAndSettle();
      await tester.enterText(field, 'blue');
      await tester.pumpAndSettle();

      tester.view.viewInsets = FakeViewPadding(bottom: keyboard);
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      expect(headerScrolls(), crosses);
      expectTypedAndFocused();
      // The field is on screen to type into.
      expect(field.hitTestable(), findsOneWidget);

      tester.view.viewInsets = FakeViewPadding.zero;
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      expect(headerScrolls(), isFalse);
      expectTypedAndFocused();
    });
  }

  testWidgets('dialog_scrolls_whole_in_a_tiny_room', (tester) async {
    tester.view
      ..physicalSize = const Size(800, 400)
      ..devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final gateway = await onChat(tester);
    gateway.emitSlots(slotsOf(customInput: longSelect(40)));
    await tester.pumpAndSettle();
    tester.view.viewInsets = const FakeViewPadding(bottom: 250);
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
    expect(find.text('asker asks'), findsOneWidget);
    expect(
      tester.getSize(find.byType(UiCustomInputView)).height,
      lessThanOrEqualTo((400 - 250) * customInputMaxFraction),
    );
  });
}

/// Run 7's first dialog: a `select` of [count] options, `Option 0` to `Option <count - 1>`.
UiCustomInput longSelect(int count) => UiCustomInput(
  asker: 'asker',
  fromTool: false,
  runId: '7',
  ext: 'asker',
  n: 1,
  catalogId: 'https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json',
  componentsJson: jsonEncode([
    {
      'id': 'root',
      'component': 'Column',
      'children': [for (var i = 0; i < count; i++) 'o$i'],
    },
    for (var i = 0; i < count; i++) ...[
      {
        'id': 'o$i',
        'component': 'Button',
        'child': 'l$i',
        'action': {
          'event': {
            'name': 'select',
            'context': {'index': i},
          },
        },
      },
      {'id': 'l$i', 'component': 'Text', 'text': 'Option $i'},
    ],
  ]),
  dataJson: '{}',
  title: 'Pick',
);
