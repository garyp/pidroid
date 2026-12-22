import 'dart:convert';
import 'dart:io';

import 'package:fl_chart/fl_chart.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/charts/charts_catalog.dart';
import 'package:pidroid/home/surface_view.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import '../fake_gateway.dart';
import '../surfaces.dart';

const basicId =
    'https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json';

Map<String, Object?> chartCall(
  String expr, {
  Object? vars,
  Map<String, Object?> extra = const {},
}) => {
  '@call': 'sample',
  'catalogId': chartsCatalogId,
  'args': {
    'expr': expr,
    'vars':
        vars ??
        {
          'a': {'@path': '/a'},
        },
    'from': 0,
    'to': 4,
    'count': 5,
    ...extra,
  },
};

List<Map<String, Object?>> messages({
  String expr = 'a*x',
  Map<String, Object?>? call,
}) => [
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
            {'label': 'y', 'points': call ?? chartCall(expr)},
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

  testWidgets('the_skills_worked_example_renders_and_follows_the_slider', (
    tester,
  ) async {
    final wire = (jsonDecode(
      File('test/fixtures/charts/worked_example.json').readAsStringSync(),
    ) as List).cast<Map<String, Object?>>();
    final gateway = await pump(tester, wire);
    expect(find.byType(LineChart), findsOneWidget);
    expect(find.byType(Slider), findsNWidgets(2));
    // The readout is the text after `Peak height:` (what the journey reads).
    String? peak() {
      final texts = [
        for (final e in find.byType(RichText).evaluate())
          (e.widget as RichText).text.toPlainText(),
      ];
      final i = texts.indexOf('Peak height:');
      return i >= 0 && i + 1 < texts.length ? texts[i + 1] : null;
    }

    expect(peak(), '2');
    final before = ys(tester).reduce((a, b) => a > b ? a : b);
    expect(before, closeTo(2, 0.01));
    await tester.drag(find.byType(Slider).first, const Offset(100, 0));
    await tester.pumpAndSettle();
    expect(ys(tester).reduce((a, b) => a > b ? a : b), greaterThan(2.5));
    expect(peak(), isNot('2'));
    expect(gateway.uiMessages.map((m) => m.messageJson), isEmpty);
  });

  testWidgets('a_bad_formula_is_sent_once_however_the_slider_moves', (
    tester,
  ) async {
    final gateway = await pump(
      tester,
      messages(expr: 'a*'),
      forwardErrors: true,
    );
    await tester.drag(find.byType(Slider), const Offset(120, 0));
    await tester.pumpAndSettle();
    await tester.drag(find.byType(Slider), const Offset(-60, 0));
    await tester.pumpAndSettle();
    expect(gateway.uiMessages, hasLength(1));
  });

  testWidgets('at_most_3_distinct_expression_errors_are_sent', (tester) async {
    final msgs = messages();
    final create = msgs.first['createSurface']! as Map<String, Object?>;
    final components = <Map<String, Object?>>[
      for (final c in create['components']! as List)
        Map<String, Object?>.from(c as Map),
    ];
    final ids = <String>[];
    for (final (i, expr) in ['a*', 'a+', 'zz', 'a (', '(a'].indexed) {
      components.add({
        ...components[3],
        'id': 'c$i',
        'series': [
          {'label': 'y', 'points': chartCall(expr)},
        ],
      });
      ids.add('c$i');
    }
    components[0]['children'] = ids;
    create['components'] = components;
    final gateway = await pump(tester, msgs, forwardErrors: true);
    expect(gateway.uiMessages.length, inInclusiveRange(1, 3));
  });

  group('vars_follow_the_catalog_schema', () {
    // Through the catalog's function schema (DynamicNumber per entry, no extra args), as the
    // agent's surface meets it, not evaluateCall directly.
    testWidgets('a_literal_number_and_a_bound_number_work', (tester) async {
      await pump(
        tester,
        messages(
          call: chartCall(
            'a*x+b',
            vars: {
              'a': {'@path': '/a'},
              'b': 1,
            },
          ),
        ),
      );
      expect(ys(tester), [1, 2, 3, 4, 5]);
    });

    // A path with no value fails the function's own check when it runs; the others fail the
    // surface's validation before that.
    for (final (name, call, refusal) in [
      (
        'a_missing_path',
        chartCall(
          'a*x',
          vars: {
            'a': {'@path': '/missing'},
          },
        ),
        'Validation failed',
      ),
      ('a_string_entry', chartCall('a*x', vars: {'a': 'two'}), 'not match'),
      ('an_extra_arg', chartCall('a*x', extra: {'bogus': 1}), 'not match'),
    ]) {
      testWidgets('${name}_is_a_surface_error_not_a_crash', (tester) async {
        final gateway = await pump(
          tester,
          messages(call: call),
          forwardErrors: true,
        );
        expect(tester.takeException(), isNull);
        expect(find.byType(LineChart), findsNothing);
        expect(gateway.uiMessages, hasLength(1));
        expect(gateway.uiMessages.single.messageJson, contains('sample'));
        expect(gateway.uiMessages.single.messageJson, contains(refusal));
      });
    }
  });
}
