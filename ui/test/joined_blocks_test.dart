import 'package:flutter/painting.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/conversation/joined_blocks.dart';

const _style = TextStyle(fontSize: 14);
const _width = 300.0;

TextPainter _painter(String text) => TextPainter(
  text: TextSpan(text: text, style: _style),
  textDirection: TextDirection.ltr,
);

/// The lines [text] wraps into, as [_width] draws it.
List<String> _lines(String text) {
  final painter = _painter(text)..layout(maxWidth: _width);
  final lines = <String>[];
  var at = 0;
  while (at < text.length) {
    final line = painter.getLineBoundary(TextPosition(offset: at));
    lines.add(text.substring(line.start, line.end).trimRight());
    at = line.end;
    if (at < text.length && '\n\u2028'.contains(text[at])) at += 1;
  }
  painter.dispose();
  // The empty line a last line break leaves.
  if (text.endsWith('\n') || text.endsWith('\u2028')) lines.add('');
  return lines;
}

JoinedText _joined(List<String> pieces, {double width = _width}) {
  final joined = JoinedText()..fit(layout: 0, width: width, painter: _painter);
  pieces.forEach(joined.add);
  return joined;
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  String whole(JoinedText j) =>
      [for (var i = 0; i < j.length; i++) '${j[i].text}${j[i].end}'].join();

  final texts = {
    'one long line of words': List.filled(3000, 'some words').join(' '),
    'no spaces': 'x' * 10000,
    'short lines and blank ones': 'a line\n\n' * 2000,
    'a blank line before a long one': '\n${'word ' * 2000}',
    'surrogate pairs': '😀' * 5000,
    'line separators': '${'some words ' * 7}\u2028' * 300,
    'right-to-left': 'שלום עולם abc ' * 1000,
  };

  for (final MapEntry(:key, value: text) in texts.entries) {
    test('blocks_wrap_as_the_whole_does: $key', () {
      // Pieces that end inside words.
      final joined = _joined([
        for (var i = 0; i < text.length; i += 4999)
          text.substring(i, (i + 4999).clamp(0, text.length)),
      ]);
      expect(joined.length, greaterThan(1));
      expect(whole(joined), text);
      expect([
        for (var i = 0; i < joined.length; i++) ..._lines(joined[i].text),
      ], _lines(text));
      for (var i = 0; i < joined.length; i++) {
        expect(joined[i].text.length, lessThanOrEqualTo(joinedBlockUnits));
        // An empty paragraph has nothing to select, so its line break would not be copied.
        expect(joined[i].text, isNotEmpty);
      }
    });
  }

  test('a_new_width_cuts_again', () {
    final text = 'some words ' * 1000;
    final joined = _joined([text]);
    joined.fit(layout: 0, width: 200, painter: _painter);
    expect(whole(joined), text);
    expect(joined.length, greaterThan(1));
  });
}
