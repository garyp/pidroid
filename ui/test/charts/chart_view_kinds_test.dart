import 'package:fl_chart/fl_chart.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/charts/chart_spec.dart';
import 'package:pidroid/charts/chart_view.dart';

ChartSpec spec(
  String kind,
  List<Object?> series, {
  Map<String, Object?> more = const {},
}) => ChartSpec.parse({
  'kind': kind,
  'description': 'Test chart',
  'series': series,
  ...more,
})!;

Future<void> pump(WidgetTester tester, ChartSpec s) => tester.pumpWidget(
  MaterialApp(
    home: Scaffold(
      body: SingleChildScrollView(child: ChartView(spec: s)),
    ),
  ),
);

Map<String, Object?> one(String label, List<Object?> points) => {
  'label': label,
  'points': points,
};

void main() {
  testWidgets('pie_sections_skip_non_positive', (tester) async {
    await pump(
      tester,
      spec('pie', [
        one('costs', [
          ['Rent', 1200],
          ['Food', 400],
          ['Skip', 0],
        ]),
      ]),
    );
    final d = tester.widget<PieChart>(find.byType(PieChart)).data;
    expect(d.sections.map((s) => s.value), [1200, 400]);
    expect(d.sections.map((s) => s.title), ['Rent', 'Food']);
  });

  testWidgets('pie_other_slice_label_is_two_lines', (tester) async {
    await pump(
      tester,
      spec('pie', [
        one('costs', [
          for (var i = 0; i < 16; i++) ['c$i', 1],
        ]),
      ]),
    );
    final d = tester.widget<PieChart>(find.byType(PieChart)).data;
    expect(d.sections.last.title, 'Other\n(5 slices)');
  });

  testWidgets('radar_pads_short_series_to_the_axes', (tester) async {
    await pump(
      tester,
      spec('radar', [
        one('a', [
          ['Speed', 3],
          ['Power', 5],
          ['Range', 4],
        ]),
        one('b', [
          ['Speed', 1],
        ]),
      ]),
    );
    final d = tester.widget<RadarChart>(find.byType(RadarChart)).data;
    expect(d.dataSets, hasLength(2));
    expect(d.dataSets[1].dataEntries.map((e) => e.value), [1, 0, 0]);
    expect(d.getTitle!(1, 0).text, 'Power');
  });

  testWidgets('radar_with_two_axes_draws_nothing_but_says_why', (tester) async {
    await pump(
      tester,
      spec('radar', [
        one('a', [
          ['A', 1],
          ['B', 2],
        ]),
      ]),
    );
    expect(find.byType(RadarChart), findsNothing);
    expect(find.text('A radar chart needs at least 3 axes.'), findsOneWidget);
  });

  testWidgets('candlestick_skips_bad_rows_and_supports_log', (tester) async {
    await pump(
      tester,
      spec(
        'candlestick',
        [
          one('px', [
            [1, 10, 12, 9, 11],
            [2, 10, 8, 9, 11],
            [3, 100, 1000, 10, 500],
          ]),
        ],
        more: {'yScale': 'log'},
      ),
    );
    final d = tester
        .widget<CandlestickChart>(find.byType(CandlestickChart))
        .data;
    expect(d.candlestickSpots, hasLength(2));
    expect(d.candlestickSpots.last.high, closeTo(3, 1e-9));
    expect(d.maxY, 3);
  });

  testWidgets('gauge_clamps_into_the_scale', (tester) async {
    await pump(
      tester,
      spec(
        'gauge',
        [
          one('t', [
            [250],
          ]),
        ],
        more: {'yMin': 0, 'yMax': 200},
      ),
    );
    final d = tester.widget<GaugeChart>(find.byType(GaugeChart)).data;
    expect([d.minValue, d.maxValue], [0, 200]);
    expect((d.rings.single as GaugeProgressRing).value, 200);
    expect(find.text('250'), findsOneWidget);
  });

  for (final kind in ChartKind.values) {
    for (final (name, series) in [
      ('no_series', <Object?>[]),
      ('series_null', null),
      ('series_without_points', [one('a', [])]),
    ]) {
      testWidgets('empty_${kind.name}_${name}_shows_no_data', (tester) async {
        final s = ChartSpec.parse({
          'kind': kind.name,
          'description': 'Test chart',
          'series': series,
        })!;
        await pump(tester, s);
        expect(tester.takeException(), isNull);
        expect(find.text('No data to show'), findsOneWidget);
        expect(find.byType(ErrorWidget), findsNothing);
      });
    }
  }
}
