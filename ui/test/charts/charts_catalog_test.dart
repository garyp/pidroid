import 'dart:convert';

import 'package:fl_chart/fl_chart.dart';
// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/charts/charts_catalog.dart';
import 'package:pidroid/home/surface_view.dart';

import '../fake_gateway.dart';
import '../surfaces.dart';

const basicId =
    'https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json';

Map<String, Object?> chartCall(String expr) => {
  '@call': 'sample',
  'catalogId': chartsCatalogId,
  'args': {
    'expr': expr,
    'vars': {
      'a': {'@path': '/a'},
    },
    'from': 0,
    'to': 4,
    'count': 5,
  },
};

List<Map<String, Object?>> messages({String expr = 'a*x'}) => [
  {
    'version': '1.0',
    'createSurface': {
      'surfaceId': 'plot',
      'catalogId': basicId,
      'components': [
        {
          'id': 'root',
          'component': 'Column',
          'children': ['slider', 'readout', 'chart'],
        },
        {
          'id': 'slider',
          'component': 'Slider',
          'label': 'a',
          'min': 0,
          'max': 10,
          'value': {'@path': '/a'},
        },
        {
          'id': 'readout',
          'component': 'Text',
          'text': {
            '@call': 'formatString',
            'args': {'value': r'Top: ${/a}'},
          },
        },
        {
          '@catalogId': chartsCatalogId,
          'id': 'chart',
          'component': 'Chart',
          'kind': 'line',
          'description': 'a times x',
          'series': [
            {'label': 'y', 'points': chartCall(expr)},
          ],
        },
      ],
      'dataModel': {'a': 1},
    },
  },
];

Future<FakeGateway> pump(
  WidgetTester tester,
  List<Map<String, Object?>> msgs, {
  bool forwardErrors = false,
}) async {
  final gateway = FakeGateway();
  await tester.pumpWidget(
    withSurfaceServices(
      gateway: gateway,
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            child: SurfaceView(
              messages: msgs,
              surfaceKey: 'plot',
              conversationId: '1',
              forwardErrors: forwardErrors,
            ),
          ),
        ),
      ),
    ),
  );
  await tester.pumpAndSettle();
  return gateway;
}

List<double> ys(WidgetTester tester) => tester
    .widget<LineChart>(find.byType(LineChart))
    .data
    .lineBarsData
    .single
    .spots
    .map((s) => s.y)
    .toList();

void main() {
  testWidgets('slider_drag_moves_the_curve_with_no_message_sent', (
    tester,
  ) async {
    final gateway = await pump(tester, messages());
    expect(ys(tester), [0, 1, 2, 3, 4]);
    expect(find.text('Top: 1'), findsOneWidget);
    await tester.drag(find.byType(Slider), const Offset(120, 0));
    await tester.pumpAndSettle();
    final y = ys(tester);
    expect(y[4], greaterThan(4));
    expect(find.text('Top: 1'), findsNothing);
    expect(gateway.calls.where((c) => c.startsWith('sendUiMessage')), isEmpty);
  });

  testWidgets('a_malformed_formula_shows_no_data_and_tells_the_agent', (
    tester,
  ) async {
    final handle = tester.ensureSemantics();
    final gateway = await pump(
      tester,
      messages(expr: 'a*'),
      forwardErrors: true,
    );
    expect(tester.takeException(), isNull);
    expect(find.bySemanticsLabel(RegExp('no data')), findsOneWidget);
    expect(find.text("This surface can't be shown."), findsNothing);
    expect(
      gateway.uiMessages.map((m) => m.messageJson).join(),
      contains('expected a value'),
    );
    handle.dispose();
  });

  testWidgets('a_stored_surface_replays_with_its_chart', (tester) async {
    final create = messages().first['createSurface']! as Map<String, Object?>;
    final surface = UiSurface(
      id: 'srf_plot',
      catalogId: basicId,
      componentsJson: jsonEncode(create['components']),
      dataJson: jsonEncode(create['dataModel']),
      surfaceKey: 'plot',
      conversationId: '1',
    );
    await tester.pumpWidget(
      withSurfaceServices(
        MaterialApp(
          home: Scaffold(
            body: SingleChildScrollView(child: SurfaceView(surface: surface)),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(ys(tester), [0, 1, 2, 3, 4]);
  });
}
