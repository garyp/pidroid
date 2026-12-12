import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/charts/chart_functions.dart';
import 'package:pidroid/charts/charts_catalog.dart';
import 'package:pidroid/charts/formula.dart';

Matcher formulaError(String text) => throwsA(
  isA<FormulaError>().having((e) => e.message, 'message', contains(text)),
);

void main() {
  test('evaluate_uses_vars', () {
    expect(
      evaluateCall({
        'expr': 'a*2',
        'vars': {'a': 3},
      }),
      6,
    );
    expect(evaluateCall({'expr': 'pi'}), closeTo(3.14159, 1e-4));
  });

  test('evaluate_gap_is_null', () {
    expect(evaluateCall({'expr': 'sqrt(-1)'}), isNull);
    expect(evaluateCall({'expr': '1/0'}), isNull);
  });

  test('sample_points_and_gaps', () {
    expect(sampleCall({'expr': 'x^2', 'from': 0, 'to': 2, 'count': 3}), [
      [0, 0],
      [1, 1],
      [2, 4],
    ]);
    final p = sampleCall({'expr': '1/x', 'from': -1, 'to': 1, 'count': 3});
    expect(p[1], [0, null]);
    expect(p[0], [-1, -1]);
  });

  test('sample_follows_vars', () {
    List<Object?> y(num a) => sampleCall({
      'expr': 'a*x',
      'vars': {'a': a},
      'from': 0,
      'to': 1,
      'count': 2,
    }).last;
    expect(y(1), [1, 1]);
    expect(y(5), [1, 5]);
  });

  test('bad_input_is_a_readable_error', () {
    expect(() => evaluateCall({'expr': 'a'}), formulaError('unknown name "a"'));
    expect(
      () => evaluateCall({
        'expr': 'a',
        'vars': {'a': 'text'},
      }),
      formulaError('"a" must be a finite number'),
    );
    expect(
      () => evaluateCall({
        'expr': 'a',
        'vars': {'a': null},
      }),
      formulaError('"a" must be a finite number'),
    );
    expect(
      () => sampleCall({'expr': 'x', 'from': 0, 'to': 1, 'count': 1000}),
      formulaError('at most 500'),
    );
    expect(
      () => sampleCall({
        'expr': 'x',
        'vars': {'x': 1},
        'from': 0,
        'to': 1,
        'count': 5,
      }),
      formulaError('x'),
    );
    expect(
      () => sampleCall({'expr': 'x', 'from': 'a', 'to': 1, 'count': 5}),
      formulaError('from'),
    );
    expect(
      () => sampleCall({'expr': 'x', 'from': 0, 'to': 1, 'count': 1}),
      formulaError('at least 2'),
    );
  });

  test('declares_two_functions', () {
    expect(chartsCatalog().functions.keys, ['evaluate', 'sample']);
  });

  test('infinite_numbers_are_refused', () {
    for (final bad in [double.infinity, double.negativeInfinity, double.nan]) {
      expect(
        () => sampleCall({'expr': 'x', 'from': 0, 'to': 1, 'count': bad}),
        formulaError('finite'),
      );
      expect(
        () => sampleCall({'expr': 'x', 'from': bad, 'to': 1, 'count': 3}),
        formulaError('finite'),
      );
      expect(
        () => sampleCall({'expr': 'x', 'from': 0, 'to': bad, 'count': 3}),
        formulaError('finite'),
      );
    }
    expect(
      () => evaluateCall({
        'expr': 'a',
        'vars': {'a': double.infinity},
      }),
      formulaError('finite'),
    );
  });

  test('x_that_overflows_is_a_gap_never_infinity', () {
    final p = sampleCall({
      'expr': 'x',
      'from': -1e308,
      'to': 1e308,
      'count': 3,
    });
    for (final point in p) {
      for (final v in point) {
        expect(v == null || (v is num && v.isFinite), isTrue, reason: '$p');
      }
    }
  });
}
