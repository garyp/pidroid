// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../agent_frame.dart';
import 'overlay.dart';

/// A tool call as the spec's fallback row (spec §7.6): a status icon, the tool's name and a
/// one-line argument summary; the text output (monospace, selectable) and the raw `details`
/// are collapsed under it. All but the status icon and the expand button is runtime-reported
/// and sits in an [AgentContentFrame].
class ToolRow extends StatefulWidget {
  const ToolRow({super.key, required this.row});

  /// A row with a tool item, a slot, or both.
  final ChatRow row;

  @override
  State<ToolRow> createState() => _ToolRowState();
}

class _ToolRowState extends State<ToolRow> {
  bool _expanded = false;

  /// `pending`, `running`, `sleeping`, `waiting`, `done` or `error`.
  String get _status {
    final slot = widget.row.slot;
    if (slot != null) return slot.status;
    final tool = widget.row.item?.tool;
    if (tool == null || !tool.done) return 'pending';
    return tool.isError ? 'error' : 'done';
  }

  @override
  Widget build(BuildContext context) {
    final row = widget.row;
    final slot = row.slot;
    final item = row.item;
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final name = item?.tool?.name ?? slot?.name ?? '';
    final summary = argsSummary(item?.tool?.argsJson);
    final output = slot != null ? (slot.output ?? '') : (item?.text ?? '');
    final details = slot != null ? slot.detailsJson : item?.tool?.detailsJson;
    final truncated = slot?.truncatedBytes ?? item?.truncatedBytes ?? 0;
    final mono = theme.textTheme.bodySmall?.copyWith(fontFamily: 'monospace');
    final (icon, tip, color) = switch (_status) {
      'running' => (Icons.sync, 'Running', scheme.primary),
      'sleeping' => (
        Icons.bedtime_outlined,
        'Sleeping',
        scheme.onSurfaceVariant,
      ),
      'waiting' => (
        Icons.pan_tool_outlined,
        'Waiting for you',
        scheme.tertiary,
      ),
      'done' => (Icons.check_circle_outline, 'Done', scheme.primary),
      'error' => (Icons.error_outline, 'Failed', scheme.error),
      _ => (Icons.schedule, 'Pending', scheme.onSurfaceVariant),
    };
    final canExpand = output.isNotEmpty || details != null;
    // The status icon and the expand button are PiDroid's; everything else is what the
    // runtime reported, so it sits in the agent box.
    return Card.outlined(
      margin: EdgeInsets.zero,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(12, 4, 4, 4),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Padding(
              padding: const EdgeInsets.only(top: 14),
              child: Tooltip(
                message: tip,
                child: Icon(icon, size: 20, color: color),
              ),
            ),
            const SizedBox(width: 8),
            Expanded(
              child: Padding(
                padding: const EdgeInsets.symmetric(vertical: 4),
                child: AgentContentFrame(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Row(
                        children: [
                          Flexible(
                            child: Text(
                              name,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: theme.textTheme.titleSmall,
                            ),
                          ),
                          const SizedBox(width: 8),
                          Expanded(
                            child: Text(
                              summary,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: theme.textTheme.bodySmall?.copyWith(
                                color: scheme.onSurfaceVariant,
                              ),
                            ),
                          ),
                        ],
                      ),
                      if (truncated > 0)
                        Text(
                          '$truncated bytes not shown',
                          style: theme.textTheme.bodySmall?.copyWith(
                            color: scheme.onSurfaceVariant,
                          ),
                        ),
                      if (_expanded) ...[
                        if (output.isNotEmpty)
                          Padding(
                            padding: const EdgeInsets.only(top: 4),
                            child: SelectableText(output, style: mono),
                          ),
                        if (details != null) ...[
                          const SizedBox(height: 8),
                          Text('Details', style: theme.textTheme.labelMedium),
                          SelectableText(details, style: mono),
                        ],
                      ],
                    ],
                  ),
                ),
              ),
            ),
            if (canExpand)
              IconButton(
                tooltip: _expanded ? 'Hide output' : 'Show output',
                icon: Icon(_expanded ? Icons.expand_less : Icons.expand_more),
                onPressed: () => setState(() => _expanded = !_expanded),
              )
            else
              const SizedBox(width: 48, height: 48),
          ],
        ),
      ),
    );
  }
}
