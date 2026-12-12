import 'package:a2ui_core/a2ui_core.dart';

import 'formula.dart';

/// Most points one `sample` call makes (also the most one chart series draws).
const maxSamples = 500;

double _number(Object? v, String what) {
  if (v is num && v.isFinite) return v.toDouble();
  throw FormulaError('$what must be a finite number');
}

Map<String, double> _vars(Object? raw, {bool allowX = false}) {
  if (raw == null) return {};
  if (raw is! Map) {
    throw const FormulaError('vars must be an object of numbers');
  }
  final out = <String, double>{};
  for (final e in raw.entries) {
    if (!allowX && e.key == 'x') {
      throw const FormulaError(
        '"x" is the sample variable: do not put it in vars',
      );
    }
    out['${e.key}'] = _number(e.value, 'variable "${e.key}"');
  }
  return out;
}

Object? _gap(double v) => v.isFinite ? v : null;

String _expr(Object? raw) {
  if (raw is! String) throw const FormulaError('expr must be a string');
  return raw;
}

/// `evaluate(expr, vars)`: the formula's value, or null (a gap) when it is not a finite number.
Object? evaluateCall(Map<String, dynamic> args) => _gap(
  Formula.cached(_expr(args['expr'])).eval(_vars(args['vars'], allowX: true)),
);

/// `sample(expr, vars, from, to, count)`: `[[x, y], ...]` for `count` evenly spaced x from
/// `from` to `to`; y is null where the formula is not a finite number.
List<List<Object?>> sampleCall(Map<String, dynamic> args) {
  final formula = Formula.cached(_expr(args['expr']));
  final vars = _vars(args['vars']);
  final from = _number(args['from'], 'from');
  final to = _number(args['to'], 'to');
  final n = _number(args['count'], 'count').round();
  if (n < 2) throw const FormulaError('count must be at least 2');
  if (n > maxSamples) throw const FormulaError('count is at most $maxSamples');
  final env = {...vars};
  return [
    for (var i = 0; i < n; i++)
      () {
        final x = from + (to - from) * i / (n - 1);
        env['x'] = x;
        return <Object?>[_numberOut(x), _gap(formula.eval(env))];
      }(),
  ];
}

/// An integral double as an int, so `[0, 1, 2]` reads as such; null (a gap) when not finite.
Object? _numberOut(double v) {
  if (!v.isFinite) return null;
  return v == v.roundToDouble() && v.abs() < 1e15 ? v.toInt() : v;
}

class _ChartFunction extends FunctionImplementation {
  _ChartFunction(FunctionApi signature, this.body)
    : super(
        name: signature.name,
        returnType: signature.returnType,
        argumentSchema: signature.argumentSchema,
        description: signature.description,
        allowedCallers: signature.declaredAllowedCallers,
        requiresUserActivation: signature.declaredRequiresUserActivation,
        definition: signature.definition,
      );

  final Object? Function(Map<String, dynamic>) body;

  @override
  Object? execute(
    Map<String, dynamic> args,
    DataContext context, [
    CancellationSignal? cancellationSignal,
  ]) => body(args);
}

/// The implementation of each function of the charts catalog, by name. Both are pure and bounded:
/// a formula never loops ([Formula]) and `sample` makes at most [maxSamples] points.
final Map<String, Object? Function(Map<String, dynamic>)> chartFunctionBodies =
    {'evaluate': evaluateCall, 'sample': sampleCall};

/// The charts catalog's functions: [signatures] (read from the catalog document) with their
/// implementations attached by name. A signature with no implementation, or an implementation
/// with no signature, is an error.
List<FunctionImplementation> chartFunctions(Iterable<FunctionApi> signatures) {
  final names = {for (final s in signatures) s.name};
  final unused = chartFunctionBodies.keys.where((n) => !names.contains(n));
  if (unused.isNotEmpty) {
    throw StateError(
      'The charts catalog document does not declare the function(s) '
      '${unused.join(', ')}',
    );
  }
  return [
    for (final signature in signatures)
      _ChartFunction(
        signature,
        chartFunctionBodies[signature.name] ??
            (throw StateError(
              'The charts catalog document declares the function '
              '"${signature.name}", which has no implementation',
            )),
      ),
  ];
}
