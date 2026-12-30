import 'package:flutter/rendering.dart' show SelectedContent;
import 'package:material_ui/material_ui.dart';

/// The most UTF-16 units of one block of [JoinedText].
const joinedBlockUnits = 4096;

/// A run of a long text, drawn as one paragraph, and the line break it ends at (empty if it
/// ends where the text wraps).
typedef TextBlock = ({String text, String end});

/// The characters after which a paragraph starts another line, whatever its width.
const _lineBreaks = '\n\u000b\u000c\u2028\u2029';

/// A long text cut into [blocks] that, stacked, look like the whole: each ends where a line of
/// the whole ends at the width and style it was cut for, at a line break if it has one and
/// otherwise where the text wraps. So a list lays out only the blocks in view.
class JoinedText {
  /// The blocks cut so far. The line break one ends at, [TextBlock.end], is not in its own
  /// text: the next block starting a new line stands for it.
  final blocks = <TextBlock>[];

  /// The text after the last cut, at most [joinedBlockUnits] long once [fit] has run.
  String tail = '';

  /// What the blocks were last cut for.
  Object? _layout;
  late TextPainter Function(String text) _painter;
  double _width = 0;

  /// The blocks to draw, the tail being the last one.
  int get length => blocks.length + (tail.isEmpty ? 0 : 1);

  TextBlock operator [](int i) =>
      i < blocks.length ? blocks[i] : (text: tail, end: '');

  /// Cuts everything again if [width] or how text is drawn has changed.
  void fit({
    required Object layout,
    required double width,
    required TextPainter Function(String text) painter,
  }) {
    _painter = painter;
    if (layout == _layout && width == _width) return;
    final whole = StringBuffer();
    for (final block in blocks) {
      whole
        ..write(block.text)
        ..write(block.end);
    }
    whole.write(tail);
    _layout = layout;
    _width = width;
    blocks.clear();
    tail = '';
    add(whole.toString());
  }

  /// Appends [text]. Before the first [fit] it only waits in [tail].
  void add(String text) {
    if (_layout == null) {
      tail += text;
      return;
    }
    var rest = tail + text;
    var from = 0;
    while (rest.length - from > joinedBlockUnits) {
      var end = from + joinedBlockUnits;
      // Not between the two halves of a surrogate pair.
      if (_isHighSurrogate(rest.codeUnitAt(end - 1))) end -= 1;
      // Searched alone: a search of [rest] would run back through all of it.
      final window = rest.substring(from, end);
      var cut = window.lastIndexOf('\n') + 1;
      // A block of a line break alone would have nothing to select, so would not be copied.
      if (cut <= 1) cut = _lastLineStart(window);
      final broken = _lineBreaks.contains(window[cut - 1]);
      blocks.add((
        text: window.substring(0, broken ? cut - 1 : cut),
        end: broken ? window[cut - 1] : '',
      ));
      from += cut;
    }
    tail = rest.substring(from);
  }

  /// Where the last line of [text] starts as it wraps: the words after that point may move
  /// with what follows, the lines before it do not. All of [text] if it is a single line.
  int _lastLineStart(String text) {
    final painter = _painter(text)..layout(maxWidth: _width);
    final start = painter
        .getLineBoundary(TextPosition(offset: text.length - 1))
        .start;
    painter.dispose();
    return start > 0 ? start : text.length;
  }

  static bool _isHighSurrogate(int unit) => unit >= 0xd800 && unit <= 0xdbff;
}

/// Block [TextBlock] of a [JoinedText], to sit in a [SelectionArea]: a selection that runs to
/// its end copies the line break it ends at.
class JoinedBlock extends StatefulWidget {
  const JoinedBlock(this.block, {super.key, required this.style});

  final TextBlock block;
  final TextStyle style;

  @override
  State<JoinedBlock> createState() => _JoinedBlockState();
}

class _JoinedBlockState extends State<JoinedBlock> {
  final _selection = _LineBreakSelection();

  @override
  void dispose() {
    _selection.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    _selection.end = widget.block.end;
    return SelectionContainer(
      delegate: _selection,
      child: Text(widget.block.text, style: widget.style),
    );
  }
}

class _LineBreakSelection extends StaticSelectionContainerDelegate {
  String end = '';

  @override
  SelectedContent? getSelectedContent() {
    final content = super.getSelectedContent();
    final range = getSelection();
    if (end.isEmpty || content == null || range == null) return content;
    final toEnd =
        range.startOffset == contentLength || range.endOffset == contentLength;
    return toEnd
        ? SelectedContent(plainText: '${content.plainText}$end')
        : content;
  }
}
