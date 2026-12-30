import 'dart:math' as math;

import 'chart_functions.dart' show maxSamples;

enum ChartKind { line, area, scatter, bar, pie, radar, candlestick, gauge }

enum AxisScale { linear, log }

const maxSeries = 4;
const maxSlices = 12;
const maxRadarAxes = 12;
const minRadarAxes = 3;
const maxTableRows = 50;

/// One series: a [label] and its [points], each normalised to the kind's shape (see
/// [ChartSpec.parse]); a cell that is not usable is null, which draws as a gap.
class ChartSeries {
  const ChartSeries(this.label, this.points);
  final String label;
  final List<List<Object?>> points;
}

/// The visible range of an axis.
class AxisRange {
  const AxisRange(this.min, this.max, {this.isEmpty = false});
  static const empty = AxisRange(0, 1, isEmpty: true);
  final double min, max;
  final bool isEmpty;
}

/// The range of the finite [values], padded by 5%, never zero wide; [min]/[max] (the agent's
/// `yMin`/`yMax`) replace the computed ends.
AxisRange autoRange(Iterable<double> values, {double? min, double? max}) {
  var lo = double.infinity, hi = double.negativeInfinity;
  for (final v in values) {
    if (!v.isFinite) continue;
    lo = math.min(lo, v);
    hi = math.max(hi, v);
  }
  if (lo > hi && min == null && max == null) return AxisRange.empty;
  if (lo > hi) {
    lo = min ?? (max! - 1);
    hi = max ?? (min! + 1);
  }
  // A span past the double range would be infinite.
  const big = 1e150;
  lo = lo.clamp(-big, big).toDouble();
  hi = hi.clamp(-big, big).toDouble();
  var span = hi - lo;
  if (span == 0) {
    span = lo == 0 ? 2 : lo.abs() * 0.2;
    lo -= span / 2;
    hi += span / 2;
  } else {
    lo -= span * 0.05;
    hi += span * 0.05;
  }
  var a = min ?? lo, b = max ?? hi;
  if (b <= a) b = a + 1;
  return AxisRange(a, b);
}

/// log10 of [v], or null (a gap) when [v] is not positive.
double? logValue(double v) {
  if (!(v > 0) || !v.isFinite) return null;
  final x = math.log(v) / math.ln10;
  // log(1000) / ln(10) is 2.9999999999999996: snap exact powers of ten.
  final r = x.roundToDouble();
  return (x - r).abs() < 1e-12 ? r : x;
}

/// The exponents of the powers of ten that label a log axis over the original values
/// [min]..[max]: from the one at or below [min] to the one at or above [max], at least two.
List<double> logTicks(double min, double max) {
  var lo = (math.log(math.max(min, 1e-300)) / math.ln10).floor();
  var hi = (math.log(math.max(max, 1e-300)) / math.ln10).ceil();
  if (hi <= lo) hi = lo + 1;
  return [for (var e = lo; e <= hi; e++) e.toDouble()];
}

/// A number as a short label: integers whole, others to three significant digits.
String fmt(double v) {
  if (v.isNaN) return 'no value';
  if (v.isInfinite) return v > 0 ? 'infinity' : '-infinity';
  if (v == v.roundToDouble() && v.abs() < 1e15) return v.toInt().toString();
  if (v.abs() >= 1000) return v.round().toString();
  var s = v.abs() < 0.001
      ? v.toStringAsExponential(2)
      : v.toStringAsPrecision(3);
  if (s.contains('.') && !s.contains('e')) {
    s = s.replaceFirst(RegExp(r'0+$'), '').replaceFirst(RegExp(r'\.$'), '');
  }
  return s == '-0' ? '0' : s;
}

class ChartTable {
  const ChartTable(this.header, this.rows, this.footer);
  final List<String> header;
  final List<List<String>> rows;
  final String? footer;
}

/// A chart, as far as the agent described it and within PiDroid's limits. Nothing here throws on
/// agent data: what cannot be used becomes a gap, and what exceeds a limit is noted: a series of
/// more than [maxSamples] points is thinned to that many, evenly spaced and keeping its ends, and
/// a pie's slices past [maxSlices] are added up in a last one.
///
/// Points by [kind] (the cell at 0 is a number unless noted):
/// line, area, scatter: `[x, y]`; bar: `[category (text or number), y]`; pie: `[label, value]`
/// (first series only, values <= 0 skipped); radar: `[axis label, value]`
/// (axes from the first series); candlestick: `[x, open, high, low, close]` (first series);
/// gauge: `[value]` (first series), on the scale [yMin]..[yMax] (default 0..100).
class ChartSpec {
  ChartSpec._({
    required this.kind,
    required this.description,
    required this.xLabel,
    required this.yLabel,
    required this.xScale,
    required this.yScale,
    required this.yMin,
    required this.yMax,
    required this.series,
    required this.notes,
    required this.drawable,
  });

  final ChartKind kind;
  final String description;
  final String? xLabel, yLabel;
  final AxisScale xScale, yScale;
  final double? yMin, yMax;
  final List<ChartSeries> series;
  final List<String> notes;

  /// Whether any series holds a point.
  bool get hasData => series.any((s) => s.points.isNotEmpty);

  /// False when the data cannot make this kind of chart (a radar with fewer than 3 axes).
  final bool drawable;

  /// `null` when `kind` or `description` is missing or not usable: the surface shows a placeholder.
  static ChartSpec? parse(Map<String, Object?> props) {
    final kind = ChartKind.values
        .where((k) => k.name == props['kind'])
        .firstOrNull;
    final description = props['description'];
    if (kind == null || description is! String || description.trim().isEmpty) {
      return null;
    }
    final notes = <String>[];
    final scalable = const {
      ChartKind.line,
      ChartKind.area,
      ChartKind.scatter,
      ChartKind.bar,
      ChartKind.candlestick,
    }.contains(kind);
    AxisScale scale(Object? v, {bool allowed = true}) =>
        allowed && v == 'log' ? AxisScale.log : AxisScale.linear;
    final xScale = scale(
      props['xScale'],
      allowed:
          scalable && kind != ChartKind.bar && kind != ChartKind.candlestick,
    );
    final yScale = scale(props['yScale'], allowed: scalable);
    double? bound(Object? v) {
      final d = v is num && v.isFinite ? v.toDouble() : null;
      return d != null && yScale == AxisScale.log && d <= 0 ? null : d;
    }

    final rawSeries = props['series'] is List
        ? props['series']! as List
        : const [];
    final firstOnly = const {
      ChartKind.pie,
      ChartKind.candlestick,
      ChartKind.gauge,
    }.contains(kind);
    final limit = firstOnly ? 1 : maxSeries;
    if (rawSeries.length > limit) {
      notes.add(
        firstOnly
            ? 'A ${kind.name} chart draws the first series only.'
            : 'Showing $limit of ${rawSeries.length} series.',
      );
    }
    final series = <ChartSeries>[];
    var cut = 0;
    final drawn = [
      for (final raw in rawSeries.take(limit)) raw is Map ? raw : const {},
    ];
    // The series of a bar chart share their categories, so they are thinned together.
    final categories = kind == ChartKind.bar ? _barCategories(drawn) : null;
    for (final (i, m) in drawn.indexed) {
      final label = m['label'] is String && (m['label']! as String).isNotEmpty
          ? m['label']! as String
          : 'series ${i + 1}';
      var rawPoints = m['points'] is List ? m['points']! as List : const [];
      // A gauge draws its first value and a radar its first axes; a pie adds up what is left.
      final thinned = !const {
        ChartKind.pie,
        ChartKind.radar,
        ChartKind.gauge,
      }.contains(kind);
      if (thinned && rawPoints.length > maxSamples) {
        cut = math.max(cut, rawPoints.length);
        if (categories == null) rawPoints = _evenly(rawPoints, maxSamples);
      }
      if (categories != null) {
        rawPoints = [
          for (final p in rawPoints)
            if (categories.contains(_category(p))) p,
        ];
      }
      // A category given twice can leave a thinned bar series still too long.
      if (categories != null && rawPoints.length > maxSamples) {
        rawPoints = _evenly(rawPoints, maxSamples);
      }
      var points = [
        for (final p
            in kind == ChartKind.pie ? rawPoints : rawPoints.take(maxSamples))
          _point(kind, p),
      ];
      if (kind == ChartKind.pie) points = _slices(points);
      series.add(ChartSeries(label, points));
    }
    if (cut > 0) {
      notes.add('Showing $maxSamples of $cut points, evenly spaced.');
    }
    var drawable = series.any((s) => s.points.isNotEmpty);
    if (kind == ChartKind.radar && drawable) {
      var axes = series.first.points.length;
      if (axes < minRadarAxes) {
        drawable = false;
        notes.add('A radar chart needs at least $minRadarAxes axes.');
      } else if (axes > maxRadarAxes) {
        axes = maxRadarAxes;
        notes.add('Showing $maxRadarAxes axes.');
        for (var i = 0; i < series.length; i++) {
          series[i] = ChartSeries(
            series[i].label,
            series[i].points.take(axes).toList(),
          );
        }
      }
    }
    return ChartSpec._(
      kind: kind,
      description: description.trim(),
      xLabel: props['xLabel'] is String ? props['xLabel']! as String : null,
      yLabel: props['yLabel'] is String ? props['yLabel']! as String : null,
      xScale: xScale,
      yScale: yScale,
      yMin: bound(props['yMin']),
      yMax: bound(props['yMax']),
      series: series,
      notes: notes,
      drawable: drawable,
    );
  }

  /// [count] of [all], evenly spaced, the first and last included.
  static List<Object?> _evenly(List<Object?> all, int count) => [
    for (var i = 0; i < count; i++) all[i * (all.length - 1) ~/ (count - 1)],
  ];

  /// The category a bar point falls in, as its axis names it.
  static String _category(Object? raw) {
    final c = _point(ChartKind.bar, raw)[0];
    return c is double ? fmt(c) : (c as String?) ?? '';
  }

  /// The categories to draw when a bar series holds too many points: [maxSamples] of those of
  /// all series, evenly spaced. `null` when no series does, or when there are no more
  /// categories than that.
  static Set<String>? _barCategories(List<Map<dynamic, dynamic>> series) {
    final points = [
      for (final m in series)
        if (m['points'] is List) m['points'] as List,
    ];
    if (!points.any((p) => p.length > maxSamples)) return null;
    final all = <String>{for (final p in points) ...p.map(_category)};
    if (all.length <= maxSamples) return null;
    return {..._evenly(all.toList(), maxSamples).cast<String>()};
  }

  /// The slices of a pie that have a positive value, at most [maxSlices]: past that, the last
  /// is the sum of those left, so that every share is of the whole.
  static List<List<Object?>> _slices(List<List<Object?>> points) {
    final positive = [
      for (final p in points)
        if (p[1] is double && (p[1]! as double) > 0) p,
    ];
    if (positive.length <= maxSlices) return positive;
    final rest = positive.sublist(maxSlices - 1);
    return [
      ...positive.take(maxSlices - 1),
      [
        'Other (${rest.length} slices)',
        // Finite, so that its share is a number.
        math.min(
          rest.fold<double>(0, (a, p) => a + (p[1]! as double)),
          double.maxFinite,
        ),
      ],
    ];
  }

  static double? _num(Object? v) =>
      v is num && v.isFinite ? v.toDouble() : null;

  static List<Object?> _point(ChartKind kind, Object? raw) {
    final p = raw is List ? raw : const [];
    Object? at(int i) => i < p.length ? p[i] : null;
    switch (kind) {
      case ChartKind.bar:
      case ChartKind.pie:
      case ChartKind.radar:
        final c = at(0);
        return [c is String ? c : _num(c), _num(at(1))];
      case ChartKind.candlestick:
        final v = [for (var i = 0; i < 5; i++) _num(at(i))];
        final bad = v.skip(1).any((e) => e == null) || v[3]! > v[2]!;
        return bad ? [v[0], null, null, null, null] : v;
      case ChartKind.gauge:
        return [_num(at(0))];
      case ChartKind.line:
      case ChartKind.area:
      case ChartKind.scatter:
        return [_num(at(0)), _num(at(1))];
    }
  }

  String get _kindName => switch (kind) {
    ChartKind.candlestick => 'Candlestick',
    _ => '${kind.name[0].toUpperCase()}${kind.name.substring(1)}',
  };

  Iterable<double> _col(int i) sync* {
    for (final s in series) {
      for (final p in s.points) {
        final v = i < p.length ? p[i] : null;
        if (v is double) yield v;
      }
    }
  }

  String _span(String name, Iterable<double> v) {
    final l = v.toList();
    if (l.isEmpty) return '';
    return '$name from ${fmt(l.reduce(math.min))} to ${fmt(l.reduce(math.max))}';
  }

  double get gaugeMin => yMin ?? 0;
  double get gaugeMax =>
      (yMax ?? 100) > gaugeMin ? (yMax ?? 100) : gaugeMin + 1;

  /// What a screen reader says for the whole chart.
  late final String summary = _summary();

  String _summary() {
    final head = '$description. ';
    final data = series.expand((s) => s.points).toList();
    if (data.isEmpty) return '$head$_kindName chart: no data.';
    if (!drawable) return '$head$_kindName chart: ${notes.last}';
    switch (kind) {
      case ChartKind.gauge:
        final v = data.isEmpty ? null : data.first[0];
        if (v is! double) return '$head$_kindName: no data.';
        return '$head$_kindName: ${fmt(v)} on a scale of ${fmt(gaugeMin)} to ${fmt(gaugeMax)}.';
      case ChartKind.pie:
        if (data.isEmpty) return '$head$_kindName chart: no data.';
        return '$head$_kindName chart, ${data.length} slice${data.length == 1 ? '' : 's'}.';
      case ChartKind.radar:
        if (data.isEmpty ||
            series.every((s) => s.points.every((p) => p[1] == null))) {
          return '$head$_kindName chart: no data.';
        }
        final n = series.first.points.length;
        return '$head$_kindName chart, $n axes, ${series.length} series: '
            '${series.map((s) => s.label).join(', ')}.';
      case ChartKind.candlestick:
        final lows = _col(3), highs = _col(2);
        if (lows.isEmpty) return '$head$_kindName chart: no data.';
        return '$head$_kindName chart, ${series.first.points.length} candles. '
            '${_span('x', _col(0))}, y from ${fmt(lows.reduce(math.min))} to ${fmt(highs.reduce(math.max))}.';
      case ChartKind.bar:
        if (_col(1).isEmpty) return '$head$_kindName chart: no data.';
        return '$head$_kindName chart, ${series.length} series: ${series.map((s) => s.label).join(', ')}. '
            '${_span('y', _col(1))}.';
      case ChartKind.line:
      case ChartKind.area:
      case ChartKind.scatter:
        if (_col(1).isEmpty) return '$head$_kindName chart: no data.';
        final parts = [
          _span('x', _col(0)),
          _span('y', _col(1)),
        ].where((e) => e.isNotEmpty);
        return '$head$_kindName chart, ${series.length} series: ${series.map((s) => s.label).join(', ')}. ${parts.join(', ')}.';
    }
  }

  /// The values as a table, at most [maxTableRows] rows (evenly spaced when more).
  late final ChartTable table = _table();

  ChartTable _table() {
    String cell(Object? v, {bool log = false}) {
      if (v is double) {
        return log && v <= 0 ? 'no value (not positive on a log axis)' : fmt(v);
      }
      return v is String ? v : 'no value';
    }

    late final List<String> header;
    final rows = <List<String>>[];
    switch (kind) {
      case ChartKind.pie:
        header = ['Slice', 'Value', 'Share'];
        final total = series
            .expand((s) => s.points)
            .fold<double>(0, (a, p) => a + (p[1]! as double));
        for (final p in series.expand((s) => s.points)) {
          rows.add([
            cell(p[0]),
            cell(p[1]),
            // Divided first: 100 times a huge value is infinite.
            '${((p[1]! as double) / total * 100).round()}%',
          ]);
        }
      case ChartKind.candlestick:
        header = [xLabel ?? 'x', 'Open', 'High', 'Low', 'Close'];
        for (final p in series.expand((s) => s.points)) {
          rows.add([for (final v in p) cell(v, log: false)]);
        }
      case ChartKind.gauge:
        header = ['Value', 'Min', 'Max'];
        final p = series.expand((s) => s.points).firstOrNull;
        rows.add([cell(p?[0]), fmt(gaugeMin), fmt(gaugeMax)]);
      case ChartKind.radar:
        header = ['Series', 'Axis', 'Value'];
        for (final s in series) {
          for (final p in s.points) {
            rows.add([s.label, cell(p[0]), cell(p[1])]);
          }
        }
      case ChartKind.bar:
        header = ['Series', xLabel ?? 'Category', yLabel ?? 'y'];
        for (final s in series) {
          for (final p in s.points) {
            rows.add([
              s.label,
              cell(p[0]),
              cell(p[1], log: yScale == AxisScale.log),
            ]);
          }
        }
      case ChartKind.line:
      case ChartKind.area:
      case ChartKind.scatter:
        header = ['Series', xLabel ?? 'x', yLabel ?? 'y'];
        for (final s in series) {
          for (final p in s.points) {
            rows.add([
              s.label,
              cell(p[0], log: xScale == AxisScale.log),
              cell(p[1], log: yScale == AxisScale.log),
            ]);
          }
        }
    }
    if (rows.length <= maxTableRows) return ChartTable(header, rows, null);
    final n = rows.length;
    return ChartTable(header, [
      for (var i = 0; i < maxTableRows; i++)
        rows[(i * n / maxTableRows).floor()],
    ], 'Showing $maxTableRows of $n');
  }
}
