import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../agent_frame.dart';
import '../src/rust/ui/api/types.dart';
import 'compact_row.dart';
import 'overlay.dart';
import 'tool_view.dart';

/// A tool call (spec §7.6), as one slim line so that the conversation's prompts and replies
/// stand out: a status icon, then the tool's name and a one-line argument summary (a tap on
/// them expands the call), and the status in words unless the call is pending or done. A tool with a view ([viewFor] over [views]) shows the view's icon, display name
/// and summary line instead, and its `components`, if any, in a [ToolViewSurface].
/// Expanded, the header wraps instead of being cut, and under it come the tool's own name
/// (when a view renames it) and one line per argument ([argsLines], as upstream's expanded
/// `formatToolCallWithArgs`), then the text output (monospace, selectable) and the
/// [detailsFacts] line; raw `details` JSON is never shown. All but the status icon and word
/// and the expand button is runtime-reported and sits in an [AgentContentFrame].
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
    // A call with a card under it waits for the user, though its task reports `sleeping`.
    if (widget.row.approvals.isNotEmpty) return 'waiting';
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
    final labelled = switch (_status) {
      'done' || 'pending' => false,
      _ => true,
    };
    void toggle() => setState(() => _expanded = !_expanded);
    final header = InkWell(
      onTap: canExpand ? toggle : null,
      child: LayoutBuilder(
        builder: (context, constraints) => Row(
          children: [
            if (view != null) ...[
              Icon(
                toolViewIcon(view.icon),
                size: 16,
                color: scheme.onSurfaceVariant,
              ),
              const SizedBox(width: 6),
            ],
            // The name takes what it needs, up to 60 % of the room left when there is a
            // summary, which gets the rest.
            ConstrainedBox(
              constraints: BoxConstraints(
                maxWidth:
                    math.max(
                      0,
                      constraints.maxWidth - (view == null ? 8 : 30),
                    ) *
                    (summary.isEmpty ? 1 : 0.6),
              ),
              child: Text(
                view?.displayName ?? name,
                maxLines: headerLines,
                overflow: headerOverflow,
                style: theme.textTheme.labelLarge,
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
      ),
    );
    // The status icon and word and the expand button are PiDroid's; everything else is what
    // the runtime reported, so it sits in the agent box. A collapsed call is one line.
    // Collapsed, the whole line expands on a tap, its margins and status included. The
    // header's own InkWell is what a screen reader and the keyboard use.
    return InkWell(
      onTap: canExpand && !_expanded ? toggle : null,
      excludeFromSemantics: true,
      canRequestFocus: false,
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          SizedBox(
            width: 16,
            height: compactRowHeight,
            child: Tooltip(
              message: tip,
              // A spinner while running, so that a live call stands out from the finished
              // ones without expanding.
              child: _status == 'running'
                  ? Center(
                      widthFactor: 1,
                      child: SizedBox.square(
                        dimension: 14,
                        child: CircularProgressIndicator(
                          strokeWidth: 2,
                          color: color,
                        ),
                      ),
                    )
                  : Icon(icon, size: 16, color: color),
            ),
          ),
          const SizedBox(width: 8),
          Expanded(
            child: Padding(
              padding: const EdgeInsets.symmetric(vertical: 3),
              child: AgentContentFrame(
                padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    header,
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
          if (labelled)
            Padding(
              padding: const EdgeInsets.only(left: 6),
              child: ConstrainedBox(
                constraints: BoxConstraints(
                  minHeight: compactRowHeight,
                  maxWidth: MediaQuery.sizeOf(context).width * 0.3,
                ),
                child: Center(
                  widthFactor: 1,
                  heightFactor: 1,
                  // The icon's tooltip already names the status to a screen reader.
                  child: ExcludeSemantics(
                    child: Text(
                      tip,
                      style: theme.textTheme.labelSmall?.copyWith(color: color),
                    ),
                  ),
                ),
              ),
            ),
          if (canExpand)
            CompactExpandButton(
              expanded: _expanded,
              tooltip: _expanded ? 'Hide output' : 'Show output',
              onPressed: toggle,
            )
          else
            const SizedBox(width: compactRowHeight),
        ],
      ),
    );
  }
}
