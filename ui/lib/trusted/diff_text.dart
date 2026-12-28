import 'package:material_ui/material_ui.dart';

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

/// A diff on a proposal card: plain monospace text, added and removed lines on a tint. One
/// [Text], so a selection copies it with its line breaks. No Markdown and no links: the lines
/// are the agent's.
class DiffText extends StatelessWidget {
  const DiffText(this.lines, {super.key, this.textKey});

  /// Each line's kind, as [unifiedDiffLines] and Rust's `UiDiffLine` name them, and its text.
  final List<(String, String)> lines;

  /// The key of the [Text] itself.
  final Key? textKey;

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
    return Text.rich(
      TextSpan(
        children: [
          for (final (i, (kind, text)) in lines.indexed) ...[
            if (i > 0) const TextSpan(text: '\n'),
            TextSpan(text: text, style: style(kind)),
          ],
        ],
      ),
      key: textKey,
      style: theme.textTheme.bodyMedium?.copyWith(fontFamily: 'monospace'),
    );
  }
}
