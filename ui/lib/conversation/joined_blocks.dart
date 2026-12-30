import 'package:flutter/rendering.dart' show SelectedContent;
import 'package:material_ui/material_ui.dart';

/// The most UTF-16 units of one block of [JoinedText].
const joinedBlockUnits = 4096;

/// A run of a long text, drawn as one paragraph.
typedef TextBlock = ({String text, bool newline});

/// A long text cut into [blocks] that, stacked, look like the whole: each ends where a line of
/// the whole ends at the width and style it was cut for, at a line break if it has one and
/// otherwise where the text wraps. So a list lays out only the blocks in view.
class JoinedText {
  /// The blocks cut so far. One with [TextBlock.newline] ends at a line break of the text,
  /// which is not in its own text: the next block starting a new line stands for it.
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
      i < blocks.length ? blocks[i] : (text: tail, newline: false);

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
      whole.write(block.text);
      if (block.newline) whole.write('\n');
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
      var cut = rest.lastIndexOf('\n', end - 1) + 1;
      if (cut <= from) cut = from + _lastLineStart(rest.substring(from, end));
      final newline = rest.codeUnitAt(cut - 1) == 0x0a;
      blocks.add((
        text: rest.substring(from, newline ? cut - 1 : cut),
        newline: newline,
      ));
      from = cut;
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
    _selection.newline = widget.block.newline;
    return SelectionContainer(
      delegate: _selection,
      child: Text(widget.block.text, style: widget.style),
    );
  }
}

class _LineBreakSelection extends StaticSelectionContainerDelegate {
  bool newline = false;

  @override
  SelectedContent? getSelectedContent() {
    final content = super.getSelectedContent();
    final range = getSelection();
    if (!newline || content == null || range == null) return content;
    final toEnd =
        range.startOffset == contentLength || range.endOffset == contentLength;
    return toEnd
        ? SelectedContent(plainText: '${content.plainText}\n')
        : content;
  }
}
