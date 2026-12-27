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

/// A run of steps as one quiet line that opens to the steps' rows.
///
/// Folded, the failed steps and those with cards still show under the line, indented beside a
/// rule; open, every step does, in order. A run of one step is its row alone. A row keeps its
/// state as the group grows, opens and closes while the row shows.
class StepGroupView extends StatelessWidget {
  const StepGroupView({
    super.key,
    required this.group,
    required this.open,
    required this.onOpen,
    required this.row,
    this.views = const [],
  });

  final StepGroup group;
  final bool open;

  /// The user opened or closed the group. Expanding a lone step's row opens it, so the row
  /// stays on screen when a second step folds the run.
  final ValueChanged<bool> onOpen;
  final StepRowBuilder row;
  final List<UiToolView> views;

  @override
  Widget build(BuildContext context) {
    final alone = group.steps.length == 1;
    final shown = alone || open ? group.steps : group.visibleFolded;
    final rule = Theme.of(context).colorScheme.outlineVariant;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (!alone)
          _StepLine(
            key: const ValueKey('line'),
            group: group,
            views: views,
            open: open,
            onTap: () => onOpen(!open),
          ),
        // A lone row is wrapped like the others, so that it keeps its state when the line
        // appears above it.
        for (final step in shown)
          Padding(
            key: ValueKey(rowKey(step)),
            padding: EdgeInsetsDirectional.only(
              start: alone ? 0 : 7,
              bottom: step.approvals.isNotEmpty && step != shown.last ? 8 : 0,
            ),
            child: DecoratedBox(
              decoration: BoxDecoration(
                border: alone
                    ? null
                    : BorderDirectional(
                        start: BorderSide(color: rule, width: 2),
                      ),
              ),
              child: Padding(
                padding: EdgeInsetsDirectional.only(start: alone ? 0 : 10),
                child: row(step, onExpanded: alone ? onOpen : null),
              ),
            ),
          ),
      ],
    );
  }
}

/// The line of a run: what waits for the user, else the current step while in progress, else
/// how many steps there were, and how long they took or how many failed.
///
/// The icons and counts are PiDroid's; a step's name and summary are what the runtime
/// reported, so they sit in an [AgentContentFrame].
class _StepLine extends StatelessWidget {
  const _StepLine({
    super.key,
    required this.group,
    required this.views,
    required this.open,
    required this.onTap,
  });

  final StepGroup group;
  final List<UiToolView> views;
  final bool open;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final muted = theme.textTheme.bodyMedium?.copyWith(
      color: scheme.onSurfaceVariant,
    );
    final waiting = group.waiting;
    final List<Widget> content;
    if (waiting != null) {
      content = [
        const CompactStatusIcon(status: 'approval'),
        const SizedBox(width: 8),
        Expanded(child: _step(context, waiting)),
        const SizedBox(width: 6),
        ConstrainedBox(
          constraints: BoxConstraints(
            maxWidth: MediaQuery.sizeOf(context).width * 0.4,
          ),
          child: Text('· waiting for you', style: muted),
        ),
      ];
    } else if (group.inProgress) {
      final current = group.current;
      content = [
        CompactStatusIcon(status: stepStatus(current)),
        const SizedBox(width: 8),
        Expanded(child: _step(context, current)),
      ];
    } else {
      final failed = group.failed;
      final took = group.durationMs;
      content = [
        CompactStatusIcon(
          status: failed > 0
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
              if (failed > 0)
                '$failed failed'
              else if (took != null)
                formatDuration(took),
            ].join(' · '),
            style: muted,
          ),
        ),
      ];
    }
    return InkWell(
      onTap: onTap,
      child: ConstrainedBox(
        constraints: const BoxConstraints(minHeight: compactRowHeight),
        child: Row(
          children: [
            ...content,
            CompactExpandButton(
              expanded: open,
              tooltip: open ? 'Hide steps' : 'Show steps',
              onPressed: onTap,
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
