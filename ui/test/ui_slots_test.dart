import 'dart:convert';

// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/app_catalog.dart';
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
}) => UiSlots(
  conversationId: '1',
  status: status,
  statusLine: statusLine,
  aboveComposer: above,
  belowComposer: below,
);

Widget host(Widget child, {FakeGateway? gateway}) => withSurfaceServices(
  gateway: gateway,
  MaterialApp(home: Scaffold(body: child)),
);

void main() {
  test('app_data_status_line_parts', () {
    Map<String, Object?> conv(Map<String, Object?> d) =>
        d['conversation']! as Map<String, Object?>;
    final none = conv(appData(null, busy: false));
    expect(none['folderPrefix'], '');
    expect(none['statsSuffix'], '');
    expect(none['modelLabel'], 'Choose model');
    final some = conv(
      appData(chatAgent(folder: '/files/repos/pidroid'), busy: false),
    );
    expect(some['folderPrefix'], 'pidroid · ');
    expect(some['statsSuffix'], ' · thinking off · 12.3k / 1M');
    expect(conv(appData(chatAgent(), busy: false))['folderPrefix'], '');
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
}
