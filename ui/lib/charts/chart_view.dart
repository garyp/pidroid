import 'dart:math' as math;

import 'package:fl_chart/fl_chart.dart';
import 'package:material_ui/material_ui.dart';

import 'chart_spec.dart';

/// The text of the tick at axis position [v] (in plot space), or null for no label there. A
/// linear axis labels every tick with its value; a log axis plots log10 and labels only the
/// powers of ten, with the original value.
String? axisLabel(double v, AxisScale scale) {
  if (scale == AxisScale.linear) return fmt(v);
  if ((v - v.round()).abs() > 1e-9) return null;
  return fmt(math.pow(10, v.round()).toDouble());
}

/// The plot-space value of [v] on an axis of [scale], or null for a gap.
double? plot(Object? v, AxisScale scale) {
  if (v is! double) return null;
  return scale == AxisScale.log ? logValue(v) : v;
}

/// The axis range over the plot-space [values]; a log axis spans whole powers of ten.
AxisRange axisRange(
  Iterable<double> values,
  AxisScale scale, {
  double? min,
  double? max,
}) {
  final lo = min == null ? null : plot(min, scale);
  final hi = max == null ? null : plot(max, scale);
  if (scale == AxisScale.linear) return autoRange(values, min: lo, max: hi);
  final finite = values.where((v) => v.isFinite).toList();
  if (finite.isEmpty && lo == null && hi == null) return AxisRange.empty;
  var a = lo ?? (finite.isEmpty ? 0 : finite.reduce(math.min).floorToDouble());
  var b = hi ?? (finite.isEmpty ? 1 : finite.reduce(math.max).ceilToDouble());
  if (b <= a) b = a + 1;
  return AxisRange(a, b);
}

/// The series colours of a chart, in order.
List<Color> seriesColors(ColorScheme s) => [
  s.primary,
  s.secondary,
  s.tertiary,
  s.error,
];

/// The start of the label of a pie's summed slice.
final _otherSlices = RegExp(r'^Other \((?=\d+ slices\)$)');

/// A chart drawn from a [ChartSpec], with a spoken summary and a table of its values.
class ChartView extends StatelessWidget {
  const ChartView({super.key, required this.spec, this.height = 240});

  final ChartSpec spec;
  final double height;

  @override
  Widget build(BuildContext context) {
    // Where the width is unbounded (a sideways-scrolling row), the stretch is to the screen's.
    return LimitedBox(
      maxWidth: MediaQuery.sizeOf(context).width,
      child: _body(context),
    );
  }

  Widget _body(BuildContext context) {
    final theme = Theme.of(context);
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Semantics(
          label: spec.summary,
          image: true,
          child: ExcludeSemantics(
            child: SizedBox(
              height: height,
              child: spec.drawable
                  ? Padding(
                      padding: const EdgeInsets.fromLTRB(4, 12, 16, 4),
                      child: _chart(context),
                    )
                  : spec.hasData
                  ? null
                  : const Center(child: Text('No data to show')),
            ),
          ),
        ),
        for (final n in spec.notes) Text(n, style: theme.textTheme.bodySmall),
        ExpansionTile(
          title: const Text('Show values'),
          dense: true,
          tilePadding: EdgeInsets.zero,
          children: [_Table(spec)],
        ),
      ],
    );
  }

  Widget _chart(BuildContext context) {
    final colors = seriesColors(Theme.of(context).colorScheme);
    return switch (spec.kind) {
      ChartKind.line || ChartKind.area => _line(context, colors),
      ChartKind.scatter => _scatter(context, colors),
      ChartKind.bar => _bar(context, colors),
      ChartKind.pie => _pie(context),
      ChartKind.radar => _radar(context, colors),
      ChartKind.candlestick => _candlestick(context, colors),
      ChartKind.gauge => _gauge(context, colors),
    };
  }

  FlTitlesData _titles(
    BuildContext context, {
    required AxisScale xScale,
    required AxisScale yScale,
    String? Function(double)? bottom,
  }) {
    final style = Theme.of(context).textTheme.labelSmall;
    AxisTitles side(
      AxisScale scale, {
      required double size,
      String? Function(double)? label,
    }) => AxisTitles(
      sideTitles: SideTitles(
        showTitles: true,
        reservedSize: size,
        interval: scale == AxisScale.log ? 1 : null,
        getTitlesWidget: (v, meta) {
          final t = (label ?? (x) => axisLabel(x, scale))(v);
          if (t == null) return const SizedBox.shrink();
          return SideTitleWidget(
            meta: meta,
            child: Text(t, style: style, maxLines: 1),
          );
        },
      ),
    );
    AxisTitles named(String? name, AxisTitles t) => name == null
        ? t
        : AxisTitles(
            axisNameWidget: Text(name, style: style),
            axisNameSize: 18,
            sideTitles: t.sideTitles,
          );
    const none = AxisTitles(sideTitles: SideTitles(showTitles: false));
    return FlTitlesData(
      leftTitles: named(spec.yLabel, side(yScale, size: 44)),
      bottomTitles: named(spec.xLabel, side(xScale, size: 24, label: bottom)),
      topTitles: none,
      rightTitles: none,
    );
  }

  /// Plot-space values of column [i] over all series.
  Iterable<double> _plotCol(int i, AxisScale scale) sync* {
    for (final s in spec.series) {
      for (final p in s.points) {
        final v = plot(p[i], scale);
        if (v != null) yield v;
      }
    }
  }

  Widget _line(BuildContext context, List<Color> colors) {
    final area = spec.kind == ChartKind.area;
    final xr = axisRange(_plotCol(0, spec.xScale), spec.xScale);
    final yr = axisRange(
      _plotCol(1, spec.yScale),
      spec.yScale,
      min: spec.yMin,
      max: spec.yMax,
    );
    final xs = _tight(xr, spec.xScale);
    return LineChart(
      duration: Duration.zero,
      LineChartData(
        minX: xs.min,
        maxX: xs.max,
        minY: yr.min,
        maxY: yr.max,
        lineTouchData: const LineTouchData(enabled: false),
        titlesData: _titles(context, xScale: spec.xScale, yScale: spec.yScale),
        borderData: FlBorderData(show: false),
        lineBarsData: [
          for (final (i, s) in spec.series.indexed)
            LineChartBarData(
              color: colors[i],
              barWidth: 2,
              dotData: _dots(s.points),
              isCurved: false,
              belowBarData: BarAreaData(
                show: area,
                color: colors[i].withValues(alpha: 0.2),
              ),
              spots: [
                for (final p in s.points)
                  switch ((plot(p[0], spec.xScale), plot(p[1], spec.yScale))) {
                    (final double x, final double y) => FlSpot(x, y),
                    _ => FlSpot.nullSpot,
                  },
              ],
            ),
        ],
      ),
    );
  }

  /// A dot only for a point with no valid neighbour on either side: a line cannot show it.
  FlDotData _dots(List<List<Object?>> points) {
    bool valid(int i) =>
        i >= 0 &&
        i < points.length &&
        plot(points[i][0], spec.xScale) != null &&
        plot(points[i][1], spec.yScale) != null;
    final isolated = <FlSpot>{
      for (var i = 0; i < points.length; i++)
        if (valid(i) && !valid(i - 1) && !valid(i + 1))
          FlSpot(
            plot(points[i][0], spec.xScale)!,
            plot(points[i][1], spec.yScale)!,
          ),
    };
    if (isolated.isEmpty) return const FlDotData(show: false);
    return FlDotData(checkToShowDot: (spot, _) => isolated.contains(spot));
  }

  /// The x range hugging the data, as wide as the data (not padded).
  AxisRange _tight(AxisRange r, AxisScale scale) {
    if (r.isEmpty || scale == AxisScale.log) return r;
    final pad = (r.max - r.min) * 0.05 / 1.1;
    final min = r.min + pad, max = r.max - pad;
    return max > min ? AxisRange(min, max) : r;
  }

  Widget _scatter(BuildContext context, List<Color> colors) {
    final xr = axisRange(_plotCol(0, spec.xScale), spec.xScale);
    final yr = axisRange(
      _plotCol(1, spec.yScale),
      spec.yScale,
      min: spec.yMin,
      max: spec.yMax,
    );
    return ScatterChart(
      duration: Duration.zero,
      ScatterChartData(
        minX: xr.min,
        maxX: xr.max,
        minY: yr.min,
        maxY: yr.max,
        scatterTouchData: ScatterTouchData(enabled: false),
        titlesData: _titles(context, xScale: spec.xScale, yScale: spec.yScale),
        borderData: FlBorderData(show: false),
        scatterSpots: [
          for (final (i, s) in spec.series.indexed)
            for (final p in s.points)
              if (plot(p[0], spec.xScale) case final double x
                  when plot(p[1], spec.yScale) != null)
                ScatterSpot(
                  x,
                  plot(p[1], spec.yScale)!,
                  dotPainter: FlDotCirclePainter(radius: 4, color: colors[i]),
                ),
        ],
      ),
    );
  }

  Widget _bar(BuildContext context, List<Color> colors) {
    // One pass over the points: the category of each (named once, by index), then the rods of
    // each category, in series order.
    final index = <String, int>{};
    final categories = <String>[];
    final rods = <List<BarChartRodData>>[];
    final values = <double>[];
    final log = spec.yScale == AxisScale.log;
    final width = math.max(4.0, 24 / spec.series.length);
    final raw = <(int, int, double)>[];
    for (final (si, s) in spec.series.indexed) {
      for (final p in s.points) {
        final c = p[0] is double
            ? fmt(p[0]! as double)
            : (p[0] as String?) ?? '';
        final ci = index.putIfAbsent(c, () {
          categories.add(c);
          rods.add([]);
          return categories.length - 1;
        });
        final y = plot(p[1], spec.yScale);
        if (y == null) continue;
        values.add(y);
        raw.add((si, ci, y));
      }
    }
    final yr = axisRange(
      log ? values : [...values, 0],
      spec.yScale,
      min: spec.yMin,
      max: spec.yMax,
    );
    for (final (si, ci, y) in raw) {
      rods[ci].add(
        BarChartRodData(
          fromY: log ? yr.min : 0,
          toY: y,
          color: colors[si],
          width: width,
        ),
      );
    }
    return BarChart(
      duration: Duration.zero,
      BarChartData(
        minY: yr.min,
        maxY: yr.max,
        barTouchData: BarTouchData(enabled: false),
        titlesData: _titles(
          context,
          xScale: AxisScale.linear,
          yScale: spec.yScale,
          bottom: (v) =>
              v == v.roundToDouble() && v >= 0 && v < categories.length
              ? categories[v.toInt()]
              : null,
        ),
        borderData: FlBorderData(show: false),
        barGroups: [
          for (var ci = 0; ci < categories.length; ci++)
            BarChartGroupData(x: ci, barRods: rods[ci]),
        ],
      ),
    );
  }

  Widget _pie(BuildContext context) {
    final points = spec.series.first.points;
    final base = HSLColor.fromColor(Theme.of(context).colorScheme.primary);
    final style = Theme.of(context).textTheme.labelSmall;
    return PieChart(
      duration: Duration.zero,
      PieChartData(
        pieTouchData: PieTouchData(enabled: false),
        sectionsSpace: 2,
        centerSpaceRadius: 24,
        sections: [
          for (final (i, p) in points.indexed)
            PieChartSectionData(
              value: p[1]! as double,
              color: base
                  .withHue((base.hue + i * 360 / points.length) % 360)
                  .toColor(),
              radius: 70,
              // The count on its own line: on one it is wider than its slice.
              title: p[0] is String
                  ? (p[0]! as String).replaceFirst(_otherSlices, 'Other\n(')
                  : fmt(p[0] as double? ?? 0),
              titleStyle: style?.copyWith(color: Colors.white),
            ),
        ],
      ),
    );
  }

  Widget _radar(BuildContext context, List<Color> colors) {
    final axes = spec.series.first.points;
    final style = Theme.of(context).textTheme.labelSmall;
    return RadarChart(
      duration: Duration.zero,
      RadarChartData(
        radarTouchData: RadarTouchData(enabled: false),
        radarShape: RadarShape.polygon,
        tickCount: 3,
        titleTextStyle: style,
        ticksTextStyle: const TextStyle(fontSize: 0, color: Colors.transparent),
        getTitle: (i, angle) => RadarChartTitle(
          text: axes[i][0] is String
              ? axes[i][0]! as String
              : fmt(axes[i][0] as double? ?? 0),
        ),
        dataSets: [
          for (final (i, s) in spec.series.indexed)
            RadarDataSet(
              borderColor: colors[i],
              fillColor: colors[i].withValues(alpha: 0.2),
              entryRadius: 3,
              // Every data set needs as many entries as the axes: a missing one is 0.
              dataEntries: [
                for (var a = 0; a < axes.length; a++)
                  RadarEntry(
                    value: a < s.points.length
                        ? (s.points[a][1] as double? ?? 0)
                        : 0,
                  ),
              ],
            ),
        ],
      ),
    );
  }

  Widget _candlestick(BuildContext context, List<Color> colors) {
    final log = spec.yScale == AxisScale.log;
    final spots = <CandlestickSpot>[];
    for (final p in spec.series.first.points) {
      final v = [for (var i = 1; i < 5; i++) plot(p[i], spec.yScale)];
      if (p[0] is! double || v.any((e) => e == null)) continue;
      spots.add(
        CandlestickSpot(
          x: p[0]! as double,
          open: v[0]!,
          high: v[1]!,
          low: v[2]!,
          close: v[3]!,
        ),
      );
    }
    final xr = axisRange([for (final s in spots) s.x], AxisScale.linear);
    final yr = axisRange(
      [
        for (final s in spots) ...[s.high, s.low],
      ],
      spec.yScale,
      min: spec.yMin,
      max: spec.yMax,
    );
    return CandlestickChart(
      duration: Duration.zero,
      CandlestickChartData(
        candlestickSpots: spots,
        candlestickTouchData: CandlestickTouchData(enabled: false),
        minX: xr.min,
        maxX: xr.max,
        minY: yr.min,
        maxY: yr.max,
        titlesData: _titles(
          context,
          xScale: AxisScale.linear,
          yScale: log ? AxisScale.log : AxisScale.linear,
        ),
        borderData: FlBorderData(show: false),
      ),
    );
  }

  Widget _gauge(BuildContext context, List<Color> colors) {
    final scheme = Theme.of(context).colorScheme;
    final raw = spec.series.first.points.firstOrNull?[0] as double?;
    final value = (raw ?? spec.gaugeMin)
        .clamp(spec.gaugeMin, spec.gaugeMax)
        .toDouble();
    return Stack(
      alignment: Alignment.center,
      children: [
        GaugeChart(
          duration: Duration.zero,
          GaugeChartData(
            minValue: spec.gaugeMin,
            maxValue: spec.gaugeMax,
            defaultRingWidth: 16,
            touchData: GaugeTouchData(enabled: false),
            rings: [
              GaugeProgressRing(
                value: value,
                color: colors[0],
                backgroundColor: scheme.surfaceContainerHighest,
                strokeCap: StrokeCap.round,
              ),
            ],
          ),
        ),
        if (raw != null)
          Text(fmt(raw), style: Theme.of(context).textTheme.headlineSmall),
      ],
    );
  }
}

class _Table extends StatelessWidget {
  const _Table(this.spec);
  final ChartSpec spec;

  @override
  Widget build(BuildContext context) {
    // Built only while the tile is open (an ExpansionTile keeps no collapsed children).
    final table = spec.table;
    final style = Theme.of(context).textTheme.bodySmall;
    Widget cell(String t, {bool head = false}) => Padding(
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 2),
      child: Text(
        t,
        style: head ? style?.copyWith(fontWeight: FontWeight.bold) : style,
      ),
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          child: Table(
            defaultColumnWidth: const IntrinsicColumnWidth(),
            children: [
              TableRow(
                children: [for (final h in table.header) cell(h, head: true)],
              ),
              for (final r in table.rows)
                TableRow(children: [for (final c in r) cell(c)]),
            ],
          ),
        ),
        if (table.footer != null) cell(table.footer!),
      ],
    );
  }
}
