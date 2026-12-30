import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/charts/chart_spec.dart';

Map<String, Object?> props(
  Object? series, {
  String kind = 'line',
  Map<String, Object?> more = const {},
}) => {'kind': kind, 'description': 'Sine wave', 'series': series, ...more};

List<Object?> pts(int n, [double Function(int)? y]) => [
  for (var i = 0; i < n; i++) [i, y == null ? i * 1.0 : y(i)],
];

ChartSpec spec(
  Object? series, {
  String kind = 'line',
  Map<String, Object?> more = const {},
}) => ChartSpec.parse(props(series, kind: kind, more: more))!;

void main() {
  test('needs_a_known_kind_and_a_description', () {
    expect(ChartSpec.parse(props([], kind: 'donut')), isNull);
    expect(ChartSpec.parse({...props([]), 'description': ''}), isNull);
    expect(ChartSpec.parse({'kind': 'line', 'series': []}), isNull);
    expect(ChartSpec.parse(props(null)), isNotNull);
  });

  test('caps_series_points_and_slices', () {
    final s = spec([
      for (var i = 0; i < 9; i++) {'label': 's$i', 'points': pts(10000)},
    ]);
    expect(s.series, hasLength(4));
    expect(s.series.first.points, hasLength(500));
    expect(s.notes.join(' '), contains('4 of 9 series'));
    expect(s.notes.join(' '), contains('500 of 10000 points'));
    final pie = spec([
      {
        'label': 'p',
        'points': [
          for (var i = 0; i < 20; i++) ['c$i', i + 1],
        ],
      },
    ], kind: 'pie');
    expect(pie.series.first.points, hasLength(12));
  });

  test('a_long_series_is_thinned_evenly_keeping_its_ends', () {
    final s = spec([
      {'label': 'a', 'points': pts(10000)},
    ]);
    final xs = [for (final p in s.series.first.points) p[0]! as double];
    expect(xs, hasLength(500));
    expect([xs.first, xs.last], [0, 9999]);
    for (var i = 1; i < xs.length; i++) {
      expect(xs[i] - xs[i - 1], closeTo(9999 / 499, 1));
    }
    expect(s.notes, ['Showing 500 of 10000 points, evenly spaced.']);
    final radar = spec([
      {'label': 'a', 'points': pts(600)},
    ], kind: 'radar');
    expect(radar.series.first.points.first[1], 0);
    expect(radar.series.first.points.last[1], 11);
    expect(radar.notes, ['Showing 12 axes.']);
  });

  test('pie_slices_past_the_last_are_added_up_so_shares_are_of_the_whole', () {
    final pie = spec([
      {
        'label': 'p',
        'points': [
          for (var i = 0; i < 20; i++) ['c$i', 5],
          ['none', 0],
        ],
      },
    ], kind: 'pie');
    final slices = pie.series.first.points;
    expect(slices, hasLength(12));
    expect(slices.first, ['c0', 5]);
    expect(slices[10], ['c10', 5]);
    expect(slices.last, ['Other (9 slices)', 45]);
    expect(pie.table.rows.first, ['c0', '5', '5%']);
    expect(pie.table.rows.last, ['Other (9 slices)', '45', '45%']);
    expect(pie.notes, isEmpty);
  });

  test(
    'bar_series_of_different_lengths_are_thinned_over_one_set_of_categories',
    () {
      List<Object?> bars(int n) => [
        for (var i = 0; i < n; i++) ['d$i', i],
      ];
      final chart = ChartSpec.parse({
        'kind': 'bar',
        'description': 'Two series',
        'series': [
          {'label': 'a', 'points': bars(600)},
          {'label': 'b', 'points': bars(400)},
        ],
      })!;
      final a = [for (final p in chart.series[0].points) p[0]! as String];
      final b = [for (final p in chart.series[1].points) p[0]! as String];
      expect(a.length, 500);
      expect([a.first, a.last], ['d0', 'd599']);
      expect(b, a.where((c) => int.parse(c.substring(1)) < 400));
    },
  );

  test('a_pie_whose_other_slice_overflows_still_has_a_table', () {
    final pie = ChartSpec.parse({
      'kind': 'pie',
      'description': 'Huge',
      'series': [
        {
          'label': 'a',
          'points': [
            for (var i = 0; i < 20; i++) ['c$i', 1e308],
          ],
        },
      ],
    })!;
    expect((pie.series.first.points.last[1]! as double).isFinite, isTrue);
    expect(pie.table.rows, hasLength(12));
  });

  test('bad_shapes_become_gaps_never_throw', () {
    final s = spec([
      {
        'label': 'a',
        'points': [
          [1, 2],
          [3],
          'x',
          [4, 'text'],
          [5, double.nan],
          [6, 7],
        ],
      },
      'not a map',
      {'points': 'nope'},
    ]);
    expect(s.series.first.points, [
      [1, 2],
      [3, null],
      [null, null],
      [4, null],
      [5, null],
      [6, 7],
    ]);
    expect(s.series, hasLength(3));
    expect(s.series[2].points, isEmpty);
  });

  test('auto_range_is_never_zero_width', () {
    expect(autoRange([5, 5, 5]).max - autoRange([5, 5, 5]).min, greaterThan(0));
    expect(autoRange([2]).min, lessThan(2));
    expect(autoRange([]).isEmpty, isTrue);
    expect(autoRange([double.nan, 1, 3]).min, lessThan(1));
    final r = autoRange([0, 10], min: -5, max: 20);
    expect([r.min, r.max], [-5, 20]);
  });

  test('log_values_and_ticks', () {
    expect(logValue(1000), closeTo(3, 1e-12));
    expect(logValue(0), isNull);
    expect(logValue(-3), isNull);
    expect(logTicks(0.5, 5000), [-1, 0, 1, 2, 3, 4]);
    expect(logTicks(20, 80), [1, 2]);
    expect(logTicks(100, 100), [2, 3]);
  });

  test('log_axis_only_where_it_applies', () {
    final line = spec(
      [
        {'label': 'a', 'points': pts(3)},
      ],
      more: {'yScale': 'log', 'xScale': 'log'},
    );
    expect([line.xScale, line.yScale], [AxisScale.log, AxisScale.log]);
    final pie = spec(
      [
        {
          'label': 'p',
          'points': [
            ['a', 1],
          ],
        },
      ],
      kind: 'pie',
      more: {'yScale': 'log'},
    );
    expect(pie.yScale, AxisScale.linear);
    expect(spec([], more: {'yScale': 'sideways'}).yScale, AxisScale.linear);
    // A bound at or below zero on a log axis is ignored.
    final b = spec([], more: {'yScale': 'log', 'yMin': 0, 'yMax': 100});
    expect([b.yMin, b.yMax], [null, 100]);
  });

  test('summary_describes_the_data', () {
    final s = spec([
      {
        'label': 'y',
        'points': [
          [0, -2.9999],
          [6.28, 3.0001],
        ],
      },
    ]);
    expect(
      s.summary,
      'Sine wave. Line chart, 1 series: y. x from 0 to 6.28, y from -3 to 3.',
    );
    expect(spec([]).summary, 'Sine wave. Line chart: no data.');
    final all = spec([
      {
        'label': 'y',
        'points': [
          [1, null],
        ],
      },
    ]);
    expect(all.summary, contains('no data'));
  });

  test('table_caps_rows_and_says_why_a_value_is_missing', () {
    final s = spec([
      {'label': 'y', 'points': pts(200)},
    ]);
    final t = s.table;
    expect(t.header, ['Series', 'x', 'y']);
    expect(t.rows, hasLength(50));
    expect(t.footer, 'Showing 50 of 200');
    final log = spec(
      [
        {
          'label': 'y',
          'points': [
            [1, 10],
            [2, 0],
            [3, -4],
            [4, null],
          ],
        },
      ],
      more: {'yScale': 'log', 'yLabel': 'gain'},
    );
    final rows = log.table.rows;
    expect(log.table.header[2], 'gain');
    expect(rows[0], ['y', '1', '10']);
    expect(rows[1][2], 'no value (not positive on a log axis)');
    expect(rows[2][2], 'no value (not positive on a log axis)');
    expect(rows[3][2], 'no value');
  });

  test('kinds_have_their_own_tables_and_summaries', () {
    final pie = spec([
      {
        'label': 'costs',
        'points': [
          ['Rent', 1200],
          ['Food', 400],
          ['Skip', 0],
        ],
      },
    ], kind: 'pie');
    expect(pie.series.first.points, hasLength(2));
    expect(pie.table.rows.first, ['Rent', '1200', '75%']);
    expect(pie.summary, contains('2 slices'));

    final candle = spec([
      {
        'label': 'px',
        'points': [
          [1, 10, 12, 9, 11],
          [2, 10, 8, 9, 11],
        ],
      },
    ], kind: 'candlestick');
    expect(candle.table.rows[0], ['1', '10', '12', '9', '11']);
    expect(candle.table.rows[1], [
      '2',
      'no value',
      'no value',
      'no value',
      'no value',
    ]);

    final radar = spec([
      {
        'label': 'a',
        'points': [
          ['Speed', 3],
          ['Power', 5],
          ['Range', 4],
        ],
      },
    ], kind: 'radar');
    expect(radar.summary, contains('3 axes'));
    expect(
      spec([
        {
          'label': 'a',
          'points': [
            ['Speed', 3],
            ['Power', 5],
          ],
        },
      ], kind: 'radar').notes.join(' '),
      contains('at least 3 axes'),
    );

    final gauge = spec(
      [
        {
          'label': 'temp',
          'points': [
            [42],
          ],
        },
      ],
      kind: 'gauge',
      more: {'yMin': 0, 'yMax': 100},
    );
    expect(gauge.summary, 'Sine wave. Gauge: 42 on a scale of 0 to 100.');
  });

  test('a_span_that_overflows_is_clamped', () {
    final r = autoRange([-1.7e308, 1.7e308]);
    expect(r.min.isFinite && r.max.isFinite, isTrue);
    expect(r.max, greaterThan(r.min));
  });
}
