import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

/// The height of a collapsed tool call or thinking line. The conversation keeps these lines
/// slim, so it is under Material's 48 dp target; the whole width of the line takes the tap.
const compactRowHeight = 36.0;

/// The icon, the words and the colour of a call's [status]: `pending`, `running`,
/// `sleeping`, `waiting` (parked on other tasks), `approval` (a card waits for the user),
/// `done`, `error` or `cancelled`.
({IconData icon, String label, Color color}) _statusStyle(
  ColorScheme scheme,
  String status,
) => switch (status) {
  'running' => (icon: Icons.sync, label: 'Running', color: scheme.primary),
  'sleeping' => (
    icon: Icons.bedtime_outlined,
    label: 'Sleeping',
    color: scheme.onSurfaceVariant,
  ),
  'waiting' => (
    icon: Icons.hourglass_empty,
    label: 'Waiting',
    color: scheme.onSurfaceVariant,
  ),
  'approval' => (
    icon: Icons.pan_tool_outlined,
    label: 'Waiting for you',
    color: scheme.tertiary,
  ),
  'done' => (
    icon: Icons.check_circle_outline,
    label: 'Done',
    color: scheme.primary,
  ),
  'error' => (icon: Icons.error_outline, label: 'Failed', color: scheme.error),
  'cancelled' => (
    icon: Icons.cancel_outlined,
    label: 'Cancelled',
    color: scheme.onSurfaceVariant,
  ),
  _ => (icon: Icons.schedule, label: 'Pending', color: scheme.onSurfaceVariant),
};

/// The status icon at the start of a call's line, a spinner while the call runs, so that a
/// live call stands out from the finished ones without expanding.
class CompactStatusIcon extends StatelessWidget {
  const CompactStatusIcon({super.key, required this.status});

  final String status;

  @override
  Widget build(BuildContext context) {
    final style = _statusStyle(Theme.of(context).colorScheme, status);
    return SizedBox(
      width: 16,
      height: compactRowHeight,
      child: Tooltip(
        message: style.label,
        child: status == 'running'
            ? Center(
                widthFactor: 1,
                child: SizedBox.square(
                  dimension: 14,
                  child: CircularProgressIndicator(
                    strokeWidth: 2,
                    color: style.color,
                  ),
                ),
              )
            : Icon(style.icon, size: 16, color: style.color),
      ),
    );
  }
}

/// The status in words, for every status but `done` and `pending`; empty for those two.
class CompactStatusWord extends StatelessWidget {
  const CompactStatusWord({super.key, required this.status, this.maxLines});

  final String status;

  /// The most lines the word takes, cut past them; null wraps it.
  final int? maxLines;

  /// Whether [status] is said in words.
  static bool says(String status) => status != 'done' && status != 'pending';

  @override
  Widget build(BuildContext context) {
    if (!says(status)) return const SizedBox.shrink();
    final theme = Theme.of(context);
    final style = _statusStyle(theme.colorScheme, status);
    // The icon's tooltip already names the status to a screen reader.
    return ExcludeSemantics(
      child: Text(
        style.label,
        maxLines: maxLines,
        overflow: maxLines == null ? null : TextOverflow.ellipsis,
        style: theme.textTheme.labelSmall?.copyWith(color: style.color),
      ),
    );
  }
}

/// A call line's [CompactStatusWord] as a column at its end.
class CompactStatusLabel extends StatelessWidget {
  const CompactStatusLabel({super.key, required this.status});

  final String status;

  @override
  Widget build(BuildContext context) {
    if (!CompactStatusWord.says(status)) return const SizedBox.shrink();
    return Padding(
      padding: const EdgeInsets.only(left: 6),
      child: ConstrainedBox(
        constraints: BoxConstraints(
          minHeight: compactRowHeight,
          maxWidth: MediaQuery.sizeOf(context).width * 0.3,
        ),
        child: Center(
          widthFactor: 1,
          heightFactor: 1,
          child: CompactStatusWord(status: status),
        ),
      ),
    );
  }
}

/// A call's one-line header: its view's icon, if any, its name and its argument summary.
/// [summary] is cut to make room for [tail], which shows whole: beside it, or on lines of
/// its own under them where it is wider than that room, as at a large font size.
/// Expanded, all of it wraps instead of being cut.
class CompactCallHeader extends StatelessWidget {
  const CompactCallHeader({
    super.key,
    this.icon,
    required this.name,
    required this.summary,
    this.tail = '',
    required this.expanded,
    this.nameShare = 0.6,
  });

  /// The most of the line the name takes when there is a summary.
  final double nameShare;

  final IconData? icon;
  final String name;
  final String summary;
  final String tail;
  final bool expanded;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final lines = expanded ? null : 1;
    final overflow = expanded ? null : TextOverflow.ellipsis;
    final nameStyle = theme.textTheme.labelLarge;
    final muted = theme.textTheme.bodySmall?.copyWith(
      color: scheme.onSurfaceVariant,
    );
    final whole = [summary, tail].where((s) => s.isNotEmpty).join(' ');
    Widget words(String data) =>
        Text(data, maxLines: lines, overflow: overflow, style: muted);
    // The width [data] takes on one line, drawn as [Text] draws it, bold text included.
    final bold = MediaQuery.boldTextOf(context)
        ? const TextStyle(fontWeight: FontWeight.bold)
        : null;
    double width(String data, TextStyle? style) {
      final painter = TextPainter(
        text: TextSpan(
          text: data,
          style: DefaultTextStyle.of(context).style.merge(style).merge(bold),
        ),
        textDirection: Directionality.of(context),
        textScaler: MediaQuery.textScalerOf(context),
      )..layout();
      final width = painter.width;
      painter.dispose();
      return width;
    }

    final iconWidth = icon == null ? 0.0 : 22.0;
    final gap = summary.isEmpty ? 0.0 : 4.0;
    return LayoutBuilder(
      builder: (context, constraints) {
        // The name takes what it needs, up to [nameShare] of the room left when there is
        // a summary, which gets the rest.
        final nameMax =
            math.max(0, constraints.maxWidth - iconWidth - 8) *
            (whole.isEmpty ? 1 : nameShare);
        final split = !expanded && tail.isNotEmpty;
        final below =
            split &&
            width(tail, muted) + gap >
                constraints.maxWidth -
                    iconWidth -
                    math.min(width(name, nameStyle), nameMax) -
                    8;
        final line = Row(
          children: [
            if (icon != null) ...[
              Icon(icon, size: 16, color: scheme.onSurfaceVariant),
              const SizedBox(width: 6),
            ],
            ConstrainedBox(
              constraints: BoxConstraints(maxWidth: nameMax.toDouble()),
              child: Text(
                name,
                maxLines: lines,
                overflow: overflow,
                style: nameStyle,
              ),
            ),
            const SizedBox(width: 8),
            Expanded(
              child: !split
                  ? words(whole)
                  : below
                  ? words(summary)
                  : Row(
                      children: [
                        Flexible(child: words(summary)),
                        SizedBox(width: gap),
                        Text(tail, maxLines: 1, style: muted),
                      ],
                    ),
            ),
          ],
        );
        if (!below) return line;
        return Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            line,
            Padding(
              padding: EdgeInsets.only(left: iconWidth),
              // What a tool reports must not make a collapsed row very tall, however it wraps.
              child: Text(
                tail,
                maxLines: 8,
                overflow: TextOverflow.ellipsis,
                style: muted,
              ),
            ),
          ],
        );
      },
    );
  }
}

/// The expand button at the end of a compact line.
class CompactExpandButton extends StatelessWidget {
  const CompactExpandButton({
    super.key,
    required this.expanded,
    required this.tooltip,
    required this.onPressed,
  });

  final bool expanded;
  final String tooltip;
  final VoidCallback onPressed;

  @override
  Widget build(BuildContext context) => IconButton(
    tooltip: tooltip,
    iconSize: 18,
    padding: EdgeInsets.zero,
    style: IconButton.styleFrom(
      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
      minimumSize: const Size.square(compactRowHeight),
      fixedSize: const Size.square(compactRowHeight),
      foregroundColor: Theme.of(context).colorScheme.onSurfaceVariant,
    ),
    icon: Icon(expanded ? Icons.expand_less : Icons.expand_more),
    onPressed: onPressed,
  );
}
