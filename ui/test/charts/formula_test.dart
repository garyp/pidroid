import 'dart:math' as math;

import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/charts/formula.dart';

double ev(String s, [Map<String, double> vars = const {}]) =>
    Formula.parse(s).eval(vars);

Matcher formulaError(String text) => throwsA(
  isA<FormulaError>().having((e) => e.message, 'message', contains(text)),
);

void main() {
  test('arithmetic_and_precedence', () {
    expect(ev('3+4*2'), 11);
    expect(ev('2^3^2'), 512);
    expect(ev('-2^2'), -4);
    expect(ev('(1+2)*3'), 9);
    expect(ev('10/4'), 2.5);
    expect(ev('--3'), 3);
    expect(ev('1.5e2 + .5'), 150.5);
  });

  test('functions_and_constants', () {
    expect(ev('sin(pi/2)'), closeTo(1, 1e-12));
    expect(ev('deg(pi)'), closeTo(180, 1e-9));
    expect(ev('rad(180)'), closeTo(math.pi, 1e-12));
    expect(ev('ln(e)'), closeTo(1, 1e-12));
    expect(ev('log(1000)'), closeTo(3, 1e-12));
    expect(ev('min(1,2,3)'), 1);
    expect(ev('max(1,2,3)'), 3);
    expect(ev('floor(2.7)+ceil(2.1)+round(2.5)'), 2 + 3 + 3);
    expect(ev('abs(-4)+sqrt(9)'), 7);
    expect(
      ev('a*sin(b*x)', {'a': 2, 'b': 1, 'x': math.pi / 2}),
      closeTo(2, 1e-12),
    );
  });

  test('if_with_comparisons', () {
    expect(ev('if(x<0, -x, x)', {'x': -3}), 3);
    expect(ev('if(x<0, -x, x)', {'x': 4}), 4);
    expect(ev('if(x>=2, 1, 0)', {'x': 2}), 1);
    expect(ev('if(x==2, 1, 0)', {'x': 3}), 0);
    expect(ev('if(x!=2, 1, 0)', {'x': 3}), 1);
  });

  test('non_numbers_are_values_not_errors', () {
    expect(ev('1/0'), double.infinity);
    expect(ev('sqrt(-1)').isNaN, isTrue);
    expect(ev('ln(0)'), double.negativeInfinity);
  });

  test('static_errors_are_readable', () {
    expect(() => ev('foo+1'), formulaError('unknown name "foo"'));
    expect(() => ev('2+'), formulaError('expected'));
    expect(() => ev('sin(1,2)'), formulaError('sin'));
    expect(() => ev('2 \$ 3'), formulaError('unexpected'));
    expect(() => ev('x' * 201), formulaError('200'));
    expect(() => ev('${'(' * 33}1${')' * 33}'), formulaError('deep'));
  });

  test('hostile_input_is_bounded', () {
    expect(ev('9^9^9^9'), double.infinity);
    expect(() => ev('(' * 10000), formulaError('200'));
    expect(() => ev('${'-' * 150}1'), formulaError('deep'));
    final f = Formula.parse(
      'sin(x)*cos(x)+sqrt(abs(x))*2^x-if(x<1,x,x/2)+min(x,3)',
    );
    final sw = Stopwatch()..start();
    for (var i = 0; i < 500; i++) {
      f.eval({'x': i / 10});
    }
    expect(sw.elapsedMilliseconds, lessThan(50));
  });

  test('cached_returns_same_instance', () {
    expect(identical(Formula.cached('x+1'), Formula.cached('x+1')), isTrue);
  });

  test('tabs_and_newlines_are_whitespace', () {
    expect(ev('1\t+\n2\r'), 3);
  });

  test('a_bad_exponent_is_named', () {
    expect(() => ev('2e'), formulaError('exponent'));
    expect(() => ev('2e+'), formulaError('exponent'));
    expect(ev('2e1'), 20);
  });
}
