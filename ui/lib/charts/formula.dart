import 'dart:math' as math;

/// A formula the agent wrote that cannot be evaluated at all (syntax, an unknown name, too
/// long, too deep, a wrong argument count). The message is written for the agent. Numeric
/// trouble (`1/0`, `sqrt(-1)`) is not an error: it is an infinite or NaN value, which a chart
/// draws as a gap.
class FormulaError implements Exception {
  const FormulaError(this.message);
  final String message;
  @override
  String toString() => message;
}

/// A parsed formula. The grammar has no loops, so evaluating costs one visit per node of the
/// tree (at most about 100 for [maxLength] characters).
///
/// Numbers, names, `+ - * / ^` (`^` is right-associative), unary minus, parentheses, the
/// constants `pi` and `e`, the functions in [_functions], and `if(a < b, then, else)` where the
/// first argument is a comparison (`< <= > >= == !=`). Angles are radians; `rad()` and `deg()`
/// convert.
class Formula {
  Formula._(this._root);

  static const maxLength = 200;
  static const maxDepth = 32;

  final _Node _root;

  static Formula parse(String source) {
    if (source.length > maxLength) {
      throw FormulaError('a formula holds at most $maxLength characters');
    }
    return Formula._(_Parser(source).parse());
  }

  static final _cache = <String, Formula>{};

  /// [parse], remembering the last 64 distinct formulas.
  static Formula cached(String source) {
    final hit = _cache.remove(source);
    if (hit != null) return _cache[source] = hit;
    final f = parse(source);
    _cache[source] = f;
    if (_cache.length > 64) _cache.remove(_cache.keys.first);
    return f;
  }

  /// The value for [vars], which may also override nothing of `pi`/`e`.
  /// Throws [FormulaError] for a name that is neither in [vars] nor a constant.
  double eval(Map<String, double> vars) => _root.eval(vars);
}

abstract class _Node {
  double eval(Map<String, double> vars);
}

class _Num extends _Node {
  _Num(this.v);
  final double v;
  @override
  double eval(Map<String, double> vars) => v;
}

class _Name extends _Node {
  _Name(this.name);
  final String name;
  @override
  double eval(Map<String, double> vars) {
    final v = vars[name];
    if (v != null) return v;
    return switch (name) {
      'pi' => math.pi,
      'e' => math.e,
      _ => throw FormulaError('unknown name "$name"'),
    };
  }
}

class _Neg extends _Node {
  _Neg(this.a);
  final _Node a;
  @override
  double eval(Map<String, double> vars) => -a.eval(vars);
}

class _Bin extends _Node {
  _Bin(this.op, this.a, this.b);
  final String op;
  final _Node a, b;
  @override
  double eval(Map<String, double> vars) {
    final x = a.eval(vars), y = b.eval(vars);
    return switch (op) {
      '+' => x + y,
      '-' => x - y,
      '*' => x * y,
      '/' => x / y,
      _ => math.pow(x, y).toDouble(),
    };
  }
}

class _If extends _Node {
  _If(this.op, this.l, this.r, this.yes, this.no);
  final String op;
  final _Node l, r, yes, no;
  @override
  double eval(Map<String, double> vars) {
    final x = l.eval(vars), y = r.eval(vars);
    final ok = switch (op) {
      '<' => x < y,
      '<=' => x <= y,
      '>' => x > y,
      '>=' => x >= y,
      '==' => x == y,
      _ => x != y,
    };
    return ok ? yes.eval(vars) : no.eval(vars);
  }
}

class _Call extends _Node {
  _Call(this.fn, this.args);
  final _Fn fn;
  final List<_Node> args;
  @override
  double eval(Map<String, double> vars) =>
      fn.run([for (final a in args) a.eval(vars)]);
}

class _Fn {
  const _Fn(this.min, this.max, this.run);
  final int min, max;
  final double Function(List<double>) run;
}

double _fold(List<double> v, double Function(double, double) f) => v.reduce(f);

final _functions = <String, _Fn>{
  'sin': _Fn(1, 1, (v) => math.sin(v[0])),
  'cos': _Fn(1, 1, (v) => math.cos(v[0])),
  'tan': _Fn(1, 1, (v) => math.tan(v[0])),
  'asin': _Fn(1, 1, (v) => math.asin(v[0])),
  'acos': _Fn(1, 1, (v) => math.acos(v[0])),
  'atan': _Fn(1, 1, (v) => math.atan(v[0])),
  'sqrt': _Fn(1, 1, (v) => math.sqrt(v[0])),
  'abs': _Fn(1, 1, (v) => v[0].abs()),
  'ln': _Fn(1, 1, (v) => math.log(v[0])),
  'log': _Fn(1, 1, (v) => math.log(v[0]) / math.ln10),
  'exp': _Fn(1, 1, (v) => math.exp(v[0])),
  'floor': _Fn(1, 1, (v) => v[0].floorToDouble()),
  'ceil': _Fn(1, 1, (v) => v[0].ceilToDouble()),
  'round': _Fn(1, 1, (v) => v[0].roundToDouble()),
  'rad': _Fn(1, 1, (v) => v[0] * math.pi / 180),
  'deg': _Fn(1, 1, (v) => v[0] * 180 / math.pi),
  'min': _Fn(1, 8, (v) => _fold(v, math.min)),
  'max': _Fn(1, 8, (v) => _fold(v, math.max)),
};

class _Parser {
  _Parser(this.s);
  final String s;
  int i = 0;
  int depth = 0;

  _Node parse() {
    final n = _expr();
    _ws();
    if (i < s.length) throw FormulaError('unexpected "${s[i]}" at ${i + 1}');
    return n;
  }

  void _ws() {
    while (i < s.length &&
        (s[i] == ' ' || s[i] == '\t' || s[i] == '\n' || s[i] == '\r')) {
      i++;
    }
  }

  bool _eat(String c) {
    _ws();
    if (i < s.length && s[i] == c) {
      i++;
      return true;
    }
    return false;
  }

  void _enter() {
    if (++depth > Formula.maxDepth) {
      throw const FormulaError('the formula is nested too deep');
    }
  }

  _Node _expr() {
    var n = _term();
    while (true) {
      if (_eat('+')) {
        n = _Bin('+', n, _term());
      } else if (_eat('-')) {
        n = _Bin('-', n, _term());
      } else {
        return n;
      }
    }
  }

  _Node _term() {
    var n = _unary();
    while (true) {
      if (_eat('*')) {
        n = _Bin('*', n, _unary());
      } else if (_eat('/')) {
        n = _Bin('/', n, _unary());
      } else {
        return n;
      }
    }
  }

  // Unary minus binds looser than ^: -2^2 is -4.
  _Node _unary() {
    if (_eat('-')) {
      _enter();
      final n = _Neg(_unary());
      depth--;
      return n;
    }
    return _power();
  }

  _Node _power() {
    final base = _atom();
    if (_eat('^')) {
      _enter();
      final n = _Bin('^', base, _unary());
      depth--;
      return n;
    }
    return base;
  }

  _Node _atom() {
    _ws();
    if (i >= s.length) throw const FormulaError('expected a value at the end');
    final c = s[i];
    if (c == '(') {
      i++;
      _enter();
      final n = _expr();
      if (!_eat(')')) throw FormulaError('expected ")" at ${i + 1}');
      depth--;
      return n;
    }
    final num = RegExp(r'(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?').matchAsPrefix(s, i);
    if (num != null) {
      i = num.end;
      if (i < s.length && (s[i] == 'e' || s[i] == 'E')) {
        throw FormulaError(
          'bad exponent in "${num[0]}${s[i]}" at ${i + 1}: write 2e3 or 2*e',
        );
      }
      return _Num(double.parse(num[0]!));
    }
    final id = RegExp(r'[A-Za-z_][A-Za-z0-9_]*').matchAsPrefix(s, i);
    if (id != null) {
      final name = id[0]!;
      i = id.end;
      if (_eat('(')) return _call(name);
      if (!_functions.containsKey(name) && name != 'if') return _checked(name);
      throw FormulaError('"$name" is a function: write $name(…)');
    }
    throw FormulaError('unexpected "$c" at ${i + 1}');
  }

  _Node _checked(String name) => _Name(name);

  _Node _call(String name) {
    _enter();
    final _Node n;
    if (name == 'if') {
      final l = _expr();
      _ws();
      final op = RegExp(r'<=|>=|==|!=|<|>').matchAsPrefix(s, i)?[0];
      if (op == null) {
        throw const FormulaError(
          'if() needs a comparison (<, <=, >, >=, ==, !=) first',
        );
      }
      i += op.length;
      final r = _expr();
      if (!_eat(',')) throw FormulaError('expected "," at ${i + 1}');
      final yes = _expr();
      if (!_eat(',')) throw FormulaError('expected "," at ${i + 1}');
      final no = _expr();
      n = _If(op, l, r, yes, no);
    } else {
      final fn = _functions[name];
      if (fn == null) throw FormulaError('unknown function "$name"');
      final args = <_Node>[];
      _ws();
      if (!(i < s.length && s[i] == ')')) {
        do {
          args.add(_expr());
        } while (_eat(','));
      }
      if (args.length < fn.min || args.length > fn.max) {
        throw FormulaError(
          '$name takes ${fn.min == fn.max ? fn.min : '${fn.min} to ${fn.max}'} argument(s), got ${args.length}',
        );
      }
      n = _Call(fn, args);
    }
    if (!_eat(')')) throw FormulaError('expected ")" at ${i + 1}');
    depth--;
    return n;
  }
}
