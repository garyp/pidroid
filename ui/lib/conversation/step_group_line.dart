import 'package:material_ui/material_ui.dart';

import '../agent_frame.dart';
import '../src/rust/ui/api/types.dart';
import 'compact_row.dart';
import 'overlay.dart';
import 'step_group.dart';
import 'tool_row.dart';

/// Builds a step's own row, with its cards; [onExpanded] is called as the user expands or
/// collapses the row.
typedef StepRowBuilder = Widget Function(
  ChatRow row, {
  ValueChanged<bool>? onExpanded,
});

/// The feed entries of a run of steps: its quiet line, then the rows under it, each an entry
/// of its own, so that a row keeps its state wherever its run begins and ends, and only the
/// rows near the screen are built.
///
/// Folded, the steps the user needs ([StepGroup.visibleFolded]) still show under the line,
/// indented beside a rule; open, every step does, in order. A run of one step is its row
/// alone. [onToggle] is called as the user opens or closes the run on its line, with the
/// line's context; expanding a lone step's row calls [onOpen], which opens it, so the row
/// stays on screen when a second step folds the run. [asking] says a tool's question is up.
List<Widget> stepEntries({
  required StepGroup group,
  required bool open,
  required ValueChanged<bool> onOpen,
  required void Function(bool open, BuildContext line) onToggle,
  required StepRowBuilder row,
  List<UiToolView> views = const [],
  bool asking = false,
}) {
  final alone = group.steps.length == 1;
  final shown = alone || open ? group.steps : group.visibleFolded;
  return [
    if (!alone)
      _StepLine(
        key: ValueKey('steps:${group.key}'),
        group: group,
        views: views,
        open: open,
        asking: asking,
        onTap: (line) => onToggle(!open, line),
      ),
    for (final step in shown)
      StepRow(
        key: ValueKey(rowKey(step)),
        underLine: !alone,
        gapBelow: step.approvals.isNotEmpty && step != shown.last,
        child: row(step, onExpanded: alone ? onOpen : null),
      ),
  ];
}

/// The feed entry of a row that is a step, or may become one. Every such row is wrapped
/// alike, in a run or not, so that it keeps its state as it moves into and out of runs.
class StepRow extends StatelessWidget {
  const StepRow({
    required super.key,
    this.underLine = false,
    this.gapBelow = false,
    required this.child,
  });

  /// Under a run's line: indented beside a rule, with no gap above.
  final bool underLine;

  /// Room after a row's cards, before the next row of the run.
  final bool gapBelow;

  final Widget child;

  @override
  Widget build(BuildContext context) {
    final rule = Theme.of(context).colorScheme.outlineVariant;
    return Padding(
      padding: EdgeInsetsDirectional.only(
        start: underLine ? 7 : 0,
        bottom: gapBelow ? 8 : 0,
      ),
      child: DecoratedBox(
        decoration: BoxDecoration(
          border: underLine
              ? BorderDirectional(start: BorderSide(color: rule, width: 2))
              : null,
        ),
        child: Padding(
          padding: EdgeInsetsDirectional.only(start: underLine ? 10 : 0),
          child: child,
        ),
      ),
    );
  }
}

/// The line of a run: how many steps there were and how many failed, saying so if the run
/// waits for the user; while it is otherwise in progress, the current step.
///
/// The icons and counts are PiDroid's; a step's name and summary are what the runtime
/// reported, so they sit in an [AgentContentFrame].
class _StepLine extends StatelessWidget {
  const _StepLine({
    super.key,
    required this.group,
    required this.views,
    required this.open,
    required this.asking,
    required this.onTap,
  });

  final StepGroup group;
  final List<UiToolView> views;
  final bool open;
  final bool asking;
  final ValueChanged<BuildContext> onTap;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final muted = theme.textTheme.bodyMedium?.copyWith(
      color: scheme.onSurfaceVariant,
    );
    final waiting = group.waiting != null || (asking && group.inProgress);
    final List<Widget> content;
    if (!waiting && group.inProgress) {
      final current = group.current;
      content = [
        CompactStatusIcon(status: stepStatus(current)),
        const SizedBox(width: 8),
        Expanded(child: _step(context, current)),
      ];
    } else {
      final failed = group.failed;
      content = [
        CompactStatusIcon(
          status: waiting
              ? 'approval'
              : failed > 0
              ? 'error'
              : group.unfinished
              ? 'pending'
              : 'done',
        ),
        const SizedBox(width: 8),
        Expanded(
          child: Text(
            [
              '${group.steps.length} steps',
              if (waiting) 'waiting for you',
              if (failed > 0) '$failed failed',
            ].join(' · '),
            style: muted,
          ),
        ),
      ];
    }
    return InkWell(
      onTap: () => onTap(context),
      child: ConstrainedBox(
        constraints: const BoxConstraints(minHeight: compactRowHeight),
        child: Row(
          children: [
            ...content,
            CompactExpandButton(
              expanded: open,
              tooltip: open ? 'Hide steps' : 'Show steps',
              onPressed: () => onTap(context),
            ),
          ],
        ),
      ),
    );
  }

  /// [step] as its own row names it.
  Widget _step(BuildContext context, ChatRow step) {
    final theme = Theme.of(context);
    final muted = theme.colorScheme.onSurfaceVariant;
    if (step.streaming != null || step.item?.kind == UiItemKind.thinking) {
      return Row(
        children: [
          Icon(Icons.psychology_outlined, size: 16, color: muted),
          const SizedBox(width: 6),
          Flexible(
            child: Text(
              step.streaming != null ? 'Thinking…' : 'Thinking',
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: theme.textTheme.labelLarge?.copyWith(color: muted),
            ),
          ),
        ],
      );
    }
    final heading = callHeading(step, views);
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 3),
      child: AgentContentFrame(
        padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
        child: CompactCallHeader(
          icon: heading.icon,
          name: heading.name,
          summary: heading.summary,
          expanded: false,
        ),
      ),
    );
  }
}
