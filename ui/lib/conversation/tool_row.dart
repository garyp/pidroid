// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../agent_frame.dart';
import '../src/rust/ui/api/types.dart';
import 'overlay.dart';
import 'tool_view.dart';

/// A tool call (spec §7.6): a status icon, then the tool's name and a one-line argument
/// summary. A tool with a view ([viewFor] over [views]) shows the view's icon, display name
/// and summary line instead, and its `components`, if any, in a [ToolViewSurface].
/// Expanded, the header wraps instead of being cut, and under it come the tool's own name
/// (when a view renames it) and one line per argument ([argsLines], as upstream's expanded
/// `formatToolCallWithArgs`), then the text output (monospace, selectable) and the
/// [detailsFacts] line; raw `details` JSON is never shown. All but the status icon and the
/// expand button is runtime-reported and sits in an [AgentContentFrame].
class ToolRow extends StatefulWidget {
  const ToolRow({
    super.key,
    required this.row,
    this.views = const [],
    this.conversationId,
    this.active,
  });

  /// The installed extensions' active versions, as `<ext>@<ver>`: an installed version's view
  /// sends its actions only while that version is active (spec §7.6); a built-in's always
  /// does. Null: every view's actions are sent.
  final Set<String>? active;

  /// The conversation the row is in (its view's actions go there).
  final String? conversationId;

  /// A row with a tool item, a slot, or both.
  final ChatRow row;

  /// The tool views (`Gateway.toolViews`): the built-ins' and the installed versions'.
  final List<UiToolView> views;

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
    final tool = item?.tool;
    final name = tool?.name ?? slot?.name ?? '';
    final output = slot != null ? (slot.output ?? '') : (item?.text ?? '');
    final details = slot != null ? slot.detailsJson : tool?.detailsJson;
    final view = slot != null
        ? viewFor(widget.views, name, ext: slot.ext, ver: slot.ver)
        : viewFor(widget.views, name, ext: tool?.ext, ver: tool?.ver);
    final summary = view == null
        ? argsSummary(tool?.argsJson)
        : renderSummary(
            view.summary,
            decodeOrNull(tool?.argsJson),
            decodeOrNull(details),
          );
    final hasComponents = view?.componentsJson != null;
    final args = argsLines(tool?.argsJson);
    // The facts line leaves out what the header's summary already shows (codemode's
    // `{details.callSummary}`).
    final facts = detailsFacts(
      details,
      skip: {
        if (view != null)
          for (final m in RegExp(
            r'\{details\.([^{}]*)\}',
          ).allMatches(view.summary))
            m[1]!,
      },
    );
    final headerLines = _expanded ? null : 1;
    final headerOverflow = _expanded ? null : TextOverflow.ellipsis;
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
    final canExpand = output.isNotEmpty || facts != null || args.isNotEmpty;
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
                          if (view != null) ...[
                            Icon(
                              toolViewIcon(view.icon),
                              size: 18,
                              color: scheme.onSurfaceVariant,
                            ),
                            const SizedBox(width: 6),
                          ],
                          Flexible(
                            child: Text(
                              view?.displayName ?? name,
                              maxLines: headerLines,
                              overflow: headerOverflow,
                              style: theme.textTheme.titleSmall,
                            ),
                          ),
                          const SizedBox(width: 8),
                          Expanded(
                            child: Text(
                              summary,
                              maxLines: headerLines,
                              overflow: headerOverflow,
                              style: theme.textTheme.bodySmall?.copyWith(
                                color: scheme.onSurfaceVariant,
                              ),
                            ),
                          ),
                        ],
                      ),
                      // Expanded, the whole call comes directly under the header, above
                      // the view's components.
                      if (_expanded)
                        for (final (i, line) in [
                          if (view != null && view.displayName != name) name,
                          ...args,
                        ].indexed)
                          Padding(
                            padding: EdgeInsets.only(top: i == 0 ? 4 : 0),
                            child: SelectableText(
                              line,
                              style: mono?.copyWith(
                                color: scheme.onSurfaceVariant,
                              ),
                            ),
                          ),
                      if (truncated > 0)
                        Text(
                          '$truncated bytes not shown',
                          style: theme.textTheme.bodySmall?.copyWith(
                            color: scheme.onSurfaceVariant,
                          ),
                        ),
                      if (view != null && hasComponents)
                        Padding(
                          padding: const EdgeInsets.only(top: 4),
                          child: ToolViewSurface(
                            view: view,
                            call: UiToolCall(
                              callId: tool?.callId ?? slot?.callId ?? '',
                              name: name,
                              argsJson: tool?.argsJson,
                              done: tool?.done ?? false,
                              isError: tool?.isError ?? false,
                              detailsJson: details,
                            ),
                            status: _status,
                            output: output,
                            surfaceKey:
                                view.builtin ||
                                    (widget.active?.contains(
                                          '${view.ext}@${view.ver}',
                                        ) ??
                                        true)
                                ? item?.key ?? 'tool:${slot?.callId ?? ''}'
                                : null,
                            conversationId: widget.conversationId,
                          ),
                        ),
                      if (_expanded) ...[
                        if (output.isNotEmpty)
                          Padding(
                            padding: const EdgeInsets.only(top: 4),
                            child: SelectableText(output, style: mono),
                          ),
                        if (facts != null)
                          Padding(
                            padding: const EdgeInsets.only(top: 4),
                            child: Text(
                              facts,
                              maxLines: 2,
                              overflow: TextOverflow.ellipsis,
                              style: theme.textTheme.bodySmall?.copyWith(
                                color: scheme.onSurfaceVariant,
                              ),
                            ),
                          ),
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
