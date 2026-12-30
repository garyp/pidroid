import 'package:diff_match_patch/diff_match_patch.dart';
import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../src/rust/ui/api/types.dart';

/// The lines of a unified diff as [DiffText] takes them: each with its kind (`header`, `hunk`,
/// `added`, `removed` or `context`), read from the line's first characters.
List<(String, String)> unifiedDiffLines(String diff) {
  final lines = diff.split('\n');
  var inHunk = false;
  return [
    for (var i = 0; i < lines.length; i++)
      () {
        final line = lines[i];
        // A line of the source can start like a file header (`-- a/x` removed reads `--- a/x`),
        // so a header is told by where it stands: the `---`, `+++`, `@@` run that starts a file.
        final fileHeader =
            line.startsWith('--- a/') &&
            i + 2 < lines.length &&
            lines[i + 1].startsWith('+++ b/') &&
            lines[i + 2].startsWith('@@');
        if (fileHeader) inHunk = false;
        if (line.startsWith('@@')) {
          inHunk = true;
          return ('hunk', line);
        }
        if (!inHunk) {
          return (
            line.startsWith('--- ') || line.startsWith('+++ ')
                ? 'header'
                : 'context',
            line,
          );
        }
        return (
          line.startsWith('+')
              ? 'added'
              : line.startsWith('-')
              ? 'removed'
              : 'context',
          line,
        );
      }(),
  ];
}

/// Most words, spaces and marks of a line that is compared word by word, and of all the lines compared in one diff.
/// Lines past either have their line colour only. Both protect the time a card takes to draw on the phone: comparing
/// [maxDiffEmphasisTokens] in lines of [maxEmphasisTokens] took 230 ms on a 4-core x86 desktop VM (Flutter test, debug),
/// and in lines of 80 took 18 ms, once per card. No phone has been measured.
const maxEmphasisTokens = 1500;
const maxDiffEmphasisTokens = 20000;

final _token = RegExp(
  r'[\p{L}\p{M}\p{N}_]+|\s+|.',
  unicode: true,
  dotAll: true,
);

/// The parts of each line that differ from the line it replaces, as `(start, end)` in the line's text. The removed
/// lines of a run pair in order with the added lines right after it. A line with no partner has none, and so has a pair
/// where more than half the words differ: there the line colour says as much.
///
/// The rows named in [continued] are later pieces of a long line split over several rows: they carry no `-` or `+`, and
/// a split line has no emphasis.
List<List<(int, int)>> wordEmphasis(
  List<(String, String)> lines, [
  Set<int> continued = const {},
]) {
  final out = List<List<(int, int)>>.generate(lines.length, (_) => const []);
  int run(int from, String kind) {
    var i = from;
    while (i < lines.length && lines[i].$1 == kind) {
      i++;
    }
    return i;
  }

  // The first row of each line of the run [from]..[to].
  List<int> starts(int from, int to) => [
    for (var i = from; i < to; i++)
      if (i == from || !continued.contains(i)) i,
  ];
  bool split(int i) => continued.contains(i) || continued.contains(i + 1);

  var budget = maxDiffEmphasisTokens;
  var i = 0;
  while (i < lines.length) {
    final added = run(i, 'removed');
    final end = run(added, 'added');
    for (final (r, a) in _zip(starts(i, added), starts(added, end))) {
      if (split(r) || split(a)) continue;
      final old = _tokens(lines[r].$2), now = _tokens(lines[a].$2);
      if (old.length > maxEmphasisTokens ||
          now.length > maxEmphasisTokens ||
          old.length + now.length > budget) {
        continue;
      }
      budget -= old.length + now.length;
      if (_compare(old, now) case (final removed, final inserted)) {
        out[r] = removed;
        out[a] = inserted;
      }
    }
    i = end > i ? end : i + 1;
  }
  return out;
}

/// The pairs of [a] and [b] in order, as far as the shorter goes.
Iterable<(int, int)> _zip(List<int> a, List<int> b) sync* {
  for (var k = 0; k < a.length && k < b.length; k++) {
    yield (a[k], b[k]);
  }
}

/// A line's words, spaces and marks, past its `-` or `+`.
List<String> _tokens(String line) => [
  for (final m in _token.allMatches(line, 1)) m[0]!,
];

/// What differs between the tokens of a removed and an added line, as ranges of each line; null when more than half the
/// words do.
(List<(int, int)>, List<(int, int)>)? _compare(List<String> a, List<String> b) {
  // The comparison is of characters: one stands for each different token.
  final codes = <String, int>{};
  String encode(List<String> line) => String.fromCharCodes([
    for (final t in line) codes.putIfAbsent(t, () => codes.length + 1),
  ]);
  // The lines are the agent's and this runs on the UI thread, so the work per pair is bounded to protect frame time: a
  // comparison that runs out of time comes out as all changed, and the lines keep their colour only.
  final diffs = diff(encode(a), encode(b), checklines: false, timeout: 0.1);

  var words = 0, changed = 0;
  var ai = 0, bi = 0, ac = 1, bc = 1;
  final ar = <(int, int)>[], br = <(int, int)>[];
  // Takes the next `n` tokens of one line, returns where they end and notes them as changed when `into` is given.
  int take(
    List<String> line,
    int index,
    int at,
    int n,
    List<(int, int)>? into,
  ) {
    var end = at;
    for (var j = index; j < index + n; j++) {
      end += line[j].length;
      if (line[j].trim().isNotEmpty) {
        words++;
        if (into != null) changed++;
      }
    }
    into?.add((at, end));
    return end;
  }

  for (final d in diffs) {
    final n = d.text.length;
    if (d.operation != DIFF_INSERT) {
      ac = take(a, ai, ac, n, d.operation == DIFF_DELETE ? ar : null);
      ai += n;
    }
    if (d.operation != DIFF_DELETE) {
      bc = take(b, bi, bc, n, d.operation == DIFF_INSERT ? br : null);
      bi += n;
    }
  }
  return changed * 2 > words ? null : (ar, br);
}

/// What stands before a row that carries on a split line, so it does not read as a line of the file. It is drawn
/// beside the text, not in it: a selection does not copy it.
const continuedMark = '↪ ';

/// A diff on a proposal card: plain monospace text, added and removed lines on a tint, and the words that differ
/// between a pair of them ([wordEmphasis]) on a stronger one, underlined. One
/// [Text], so a selection copies it with its line breaks. No Markdown and no links: the lines
/// are the agent's.
class DiffText extends StatefulWidget {
  const DiffText(
    this.lines, {
    super.key,
    this.textKey,
    this.continued = const {},
  });

  /// The diff as Rust pages it.
  DiffText.rows(List<UiDiffLine> rows, {super.key, this.textKey})
    : lines = [for (final r in rows) (r.kind, r.text)],
      continued = {
        for (final (i, r) in rows.indexed)
          if (r.continued) i,
      };

  /// The indexes of [lines] that are later pieces of a split line.
  final Set<int> continued;

  /// Each line's kind, as [unifiedDiffLines] and Rust's `UiDiffLine` name them, and its text.
  final List<(String, String)> lines;

  /// The key of the [Text] itself.
  final Key? textKey;

  @override
  State<DiffText> createState() => _DiffTextState();
}

class _DiffTextState extends State<DiffText> {
  // Made once for the lines shown: a card rebuilds for its buttons, and comparing words is the slow part.
  late List<List<(int, int)>> _emphasis = _compared();

  List<List<(int, int)>> _compared() =>
      wordEmphasis(widget.lines, widget.continued);

  @override
  void didUpdateWidget(DiffText oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!listEquals(oldWidget.lines, widget.lines) ||
        !setEquals(oldWidget.continued, widget.continued)) {
      _emphasis = _compared();
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final dark = theme.brightness == Brightness.dark;
    final alpha = dark ? 0.32 : 0.18;
    final added = Colors.green.withValues(alpha: alpha);
    final removed = Colors.red.withValues(alpha: alpha);
    TextStyle? style(String kind) => switch (kind) {
      'added' => TextStyle(backgroundColor: added),
      'removed' => TextStyle(backgroundColor: removed),
      'header' => const TextStyle(fontWeight: FontWeight.bold),
      'hunk' => TextStyle(color: theme.colorScheme.onSurfaceVariant),
      _ => null,
    };
    final strong = dark ? 0.58 : 0.4;
    TextStyle changed(String kind) => TextStyle(
      backgroundColor: (kind == 'added' ? Colors.green : Colors.red).withValues(
        alpha: strong,
      ),
      decoration: TextDecoration.underline,
    );
    final lines = widget.lines, emphasis = _emphasis;
    TextSpan span(int i, String kind, String text) {
      if (emphasis[i].isEmpty) return TextSpan(text: text, style: style(kind));
      var at = 0;
      final parts = <TextSpan>[];
      for (final (start, end) in emphasis[i]) {
        if (start > at) {
          parts.add(
            TextSpan(text: text.substring(at, start), style: style(kind)),
          );
        }
        parts.add(
          TextSpan(text: text.substring(start, end), style: changed(kind)),
        );
        at = end;
      }
      if (at < text.length) {
        parts.add(TextSpan(text: text.substring(at), style: style(kind)));
      }
      return TextSpan(children: parts);
    }

    // Spaces at the very end of a line get no shade or underline, so an invisible character follows them: a change
    // of trailing spaces shows. Rust replaces any U+2060 in the content (`card_unsafe`), so this one cannot be mistaken
    // for the file's: change neither without the other.
    TextSpan whole(int i, String kind, String text) {
      final line = span(i, kind, text);
      final spaced =
          (kind == 'added' || kind == 'removed') && text.trimRight() != text;
      return spaced
          ? TextSpan(
              children: [
                line,
                TextSpan(text: '\u2060', style: style(kind)),
              ],
            )
          : line;
    }

    return Text.rich(
      TextSpan(
        children: [
          for (final (i, (kind, text)) in lines.indexed) ...[
            if (i > 0) const TextSpan(text: '\n'),
            if (widget.continued.contains(i))
              WidgetSpan(
                alignment: PlaceholderAlignment.baseline,
                baseline: TextBaseline.alphabetic,
                child: SelectionContainer.disabled(
                  child: Text(
                    continuedMark,
                    semanticsLabel: 'line continued',
                    style: theme.textTheme.bodyMedium?.copyWith(
                      fontFamily: 'monospace',
                      color: theme.colorScheme.primary,
                      fontWeight: FontWeight.bold,
                    ),
                  ),
                ),
              ),
            whole(i, kind, text),
          ],
        ],
      ),
      key: widget.textKey,
      style: theme.textTheme.bodyMedium?.copyWith(fontFamily: 'monospace'),
    );
  }
}
