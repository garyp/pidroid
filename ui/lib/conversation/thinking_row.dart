import 'package:material_ui/material_ui.dart';

import '../agent_frame.dart';
import '../safe_markdown.dart';
import 'compact_row.dart';

/// The model's thinking (app-test fix-ups Task 3), collapsed until the user expands it.
///
/// The header is one slim line of PiDroid's chrome, expanded by a tap anywhere on it: a
/// `psychology_outlined` icon, `Thinking` (`Thinking…` while [streaming]) and the expand
/// button. Expanded, [text] (runtime-reported Markdown)
/// shows in an [AgentContentFrame], italic and in `onSurfaceVariant` as upstream draws
/// thinking (pi-coding-agent 1.8.0 `assistant-message.js` L141–149: the `thinkingText`
/// color, italic), then, when [redacted], PiDroid's note that the provider redacted some.
class ThinkingRow extends StatefulWidget {
  const ThinkingRow({
    super.key,
    required this.text,
    required this.redacted,
    this.streaming = false,
    this.onExpanded,
  });

  /// Called as the user expands or collapses the row.
  final ValueChanged<bool>? onExpanded;

  /// The reasoning as Markdown; empty when all of it was redacted.
  final String text;

  /// The provider redacted some of the reasoning.
  final bool redacted;

  /// The reasoning of the answer being streamed.
  final bool streaming;

  @override
  State<ThinkingRow> createState() => _ThinkingRowState();
}

class _ThinkingRowState extends State<ThinkingRow>
    with AutomaticKeepAliveClientMixin {
  bool _expanded = false;

  /// What the user opened stays open when the row scrolls far away.
  @override
  bool get wantKeepAlive => _expanded;

  void _toggle() {
    setState(() => _expanded = !_expanded);
    updateKeepAlive();
    widget.onExpanded?.call(_expanded);
  }

  @override
  Widget build(BuildContext context) {
    super.build(context);
    final theme = Theme.of(context);
    final muted = theme.colorScheme.onSurfaceVariant;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        InkWell(
          onTap: _toggle,
          child: ConstrainedBox(
            constraints: const BoxConstraints(minHeight: compactRowHeight),
            child: Row(
              children: [
                Icon(Icons.psychology_outlined, size: 16, color: muted),
                const SizedBox(width: 8),
                Expanded(
                  child: Text(
                    widget.streaming ? 'Thinking…' : 'Thinking',
                    style: theme.textTheme.labelLarge?.copyWith(color: muted),
                  ),
                ),
                CompactExpandButton(
                  expanded: _expanded,
                  tooltip: _expanded ? 'Hide thinking' : 'Show thinking',
                  onPressed: _toggle,
                ),
              ],
            ),
          ),
        ),
        if (_expanded) ...[
          if (widget.text.isNotEmpty)
            AgentContentFrame(
              capped: false,
              child: Theme(
                data: _thinkingTheme(theme),
                child: SafeMarkdown(widget.text),
              ),
            ),
          if (widget.redacted)
            Padding(
              padding: const EdgeInsets.only(top: 4),
              child: Text(
                'Some reasoning was redacted by the provider.',
                style: theme.textTheme.bodySmall?.copyWith(color: muted),
              ),
            ),
        ],
      ],
    );
  }
}

/// [theme] with every text style italic and in `onSurfaceVariant`, for [SafeMarkdown]'s
/// sheet (`MarkdownStyleSheet.fromTheme`).
ThemeData _thinkingTheme(ThemeData theme) {
  final muted = theme.colorScheme.onSurfaceVariant;
  const italic = TextStyle(fontStyle: FontStyle.italic);
  final text = theme.textTheme
      .apply(bodyColor: muted, displayColor: muted)
      .merge(
        const TextTheme(
          displayLarge: italic,
          displayMedium: italic,
          displaySmall: italic,
          headlineLarge: italic,
          headlineMedium: italic,
          headlineSmall: italic,
          titleLarge: italic,
          titleMedium: italic,
          titleSmall: italic,
          bodyLarge: italic,
          bodyMedium: italic,
          bodySmall: italic,
          labelLarge: italic,
          labelMedium: italic,
          labelSmall: italic,
        ),
      );
  return theme.copyWith(textTheme: text);
}
