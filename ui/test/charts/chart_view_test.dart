import 'package:fl_chart/fl_chart.dart';
// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/charts/chart_spec.dart';
import 'package:pidroid/charts/chart_view.dart';

ChartSpec spec(
  String kind,
  List<Object?> points, {
  Map<String, Object?> more = const {},
}) => ChartSpec.parse({
  'kind': kind,
  'description': 'Test chart',
  'series': [
    {'label': 'y', 'points': points},
  ],
  ...more,
})!;

Future<void> pump(WidgetTester tester, ChartSpec s) => tester.pumpWidget(
  MaterialApp(
    home: Scaffold(
      body: SingleChildScrollView(child: ChartView(spec: s)),
    ),
  ),
);

const sine = [
  [0, 0],
  [1, 2],
  [2, null],
  [3, -1],
];

void main() {
  testWidgets('line_draws_spots_and_a_gap', (tester) async {
    await pump(tester, spec('line', sine));
    final data = tester.widget<LineChart>(find.byType(LineChart)).data;
    final spots = data.lineBarsData.single.spots;
    expect(spots, hasLength(4));
    expect(spots[2].isNull(), isTrue);
    expect([spots[1].x, spots[1].y], [1, 2]);
    expect(data.lineBarsData.single.belowBarData.show, isFalse);
  });

  testWidgets('area_has_a_fill', (tester) async {
    await pump(tester, spec('area', sine));
    final data = tester.widget<LineChart>(find.byType(LineChart)).data;
    expect(data.lineBarsData.single.belowBarData.show, isTrue);
  });

  testWidgets('scatter_and_bar', (tester) async {
    await pump(tester, spec('scatter', sine));
    final sc = tester.widget<ScatterChart>(find.byType(ScatterChart)).data;
    expect(sc.scatterSpots, hasLength(3));
    await pump(
      tester,
      spec('bar', [
        ['a', 3],
        ['b', 5],
        ['c', null],
      ]),
    );
    final bar = tester.widget<BarChart>(find.byType(BarChart)).data;
    expect(bar.barGroups, hasLength(3));
    expect(bar.barGroups[1].barRods.single.toY, 5);
    expect(bar.barGroups[2].barRods, isEmpty);
    expect(bar.minY, lessThanOrEqualTo(0));
  });

  testWidgets('semantics_summary_and_table', (tester) async {
    final handle = tester.ensureSemantics();
    final s = spec('line', sine);
    await pump(tester, s);
    expect(find.bySemanticsLabel(s.summary), findsOneWidget);
    expect(find.text('no value'), findsNothing);
    await tester.tap(find.text('Show values'));
    await tester.pumpAndSettle();
    expect(find.text('no value'), findsOneWidget);
    expect(find.text('Series'), findsOneWidget);
    handle.dispose();
  });

  testWidgets('changed_spec_redraws_at_once', (tester) async {
    await pump(tester, spec('line', sine));
    await pump(
      tester,
      spec('line', [
        [0, 5],
        [1, 6],
      ]),
    );
    final data = tester.widget<LineChart>(find.byType(LineChart)).data;
    expect(data.lineBarsData.single.spots.map((s) => s.y), [5, 6]);
  });

  testWidgets('log_axis_plots_log10_and_gaps_non_positive', (tester) async {
    await pump(
      tester,
      spec(
        'line',
        [
          [1, 1],
          [2, 100],
          [3, 0],
          [4, 1000],
        ],
        more: {'yScale': 'log'},
      ),
    );
    final data = tester.widget<LineChart>(find.byType(LineChart)).data;
    final spots = data.lineBarsData.single.spots;
    expect(spots.map((s) => s.isNull() ? null : s.y), [0, 2, null, 3]);
    expect([data.minY, data.maxY], [0, 3]);
    await tester.tap(find.text('Show values'));
    await tester.pumpAndSettle();
    expect(find.text('no value (not positive on a log axis)'), findsOneWidget);
  });

  test('axis_labels', () {
    expect(axisLabel(2.5, AxisScale.linear), '2.5');
    expect(axisLabel(3, AxisScale.log), '1000');
    expect(axisLabel(-1, AxisScale.log), '0.1');
    expect(axisLabel(1.5, AxisScale.log), isNull);
  });

  test('log_axis_range_spans_whole_decades', () {
    final r = axisRange([1.3, 1.9], AxisScale.log);
    expect([r.min, r.max], [1, 2]);
    final b = axisRange([1.3, 1.9], AxisScale.log, min: 5, max: 500);
    expect([b.min, b.max], closeTo2(0.699, 2.699));
  });
}

Matcher closeTo2(double a, double b) =>
    orderedEquals([closeTo(a, 1e-3), closeTo(b, 1e-3)]);
