// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../src/rust/ui/api/types.dart';
import 'tool_view.dart' show oneLine;

/// How an extension run's row reads its state: [waiting] while one of its approval cards
/// is pending, [running] while its run has not ended, else [done].
enum RunRowStatus { running, waiting, done }

/// The status of run [run]: its pending cards ([approvals]) first, then whether Rust still
/// holds the run ([liveRuns], `UiSlots.liveRuns`).
RunRowStatus runRowStatus(
  UiRunRow run,
  List<UiApproval> approvals,
  List<String> liveRuns,
) {
  if (approvals.isNotEmpty) return RunRowStatus.waiting;
  return liveRuns.contains(run.taskId)
      ? RunRowStatus.running
      : RunRowStatus.done;
}

/// The words of [status] on the row.
String runStatusText(RunRowStatus status) => switch (status) {
  RunRowStatus.running => 'Running',
  RunRowStatus.waiting => 'Waiting for approval',
  RunRowStatus.done => 'Done',
};

/// The row's headline: `Ran /<label> · <ext>` for a command ([label] is the `/` sheet's
/// label, `/review:2` when two extensions share the name; `/<command>` when the sheet no
/// longer lists it), `Action <name> · <ext>` for a tap on the extension's surface. The
/// extension name is the one Rust routed the run to; the command name passed Rust's name
/// check.
String runHeadline(UiRunRow run, {String? label}) => run.command == null
    ? 'Action ${oneLine(run.action ?? '')} · ${run.ext}'
    : 'Ran ${label ?? '/${run.command}'} · ${run.ext}';

/// An extension run in the chat (a command, or a tap whose run asked the user): its
/// headline, the text typed after the command, and its status. The conversation page puts
/// the run's approval cards under it, as under a tool call's row.
class RunRow extends StatelessWidget {
  const RunRow({
    super.key,
    required this.run,
    required this.status,
    this.label,
  });

  final UiRunRow run;
  final RunRowStatus status;

  /// The command's label in the `/` sheet ([UiCommand.label]), if it is listed.
  final String? label;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final args = oneLine(run.args);
    return Card(
      margin: EdgeInsets.zero,
      child: ListTile(
        dense: true,
        leading: Icon(
          run.command == null ? Icons.touch_app_outlined : Icons.terminal,
        ),
        title: Text(
          runHeadline(run, label: label),
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
        ),
        subtitle: args.isEmpty
            ? null
            : Text(args, maxLines: 1, overflow: TextOverflow.ellipsis),
        trailing: Text(runStatusText(status), style: theme.textTheme.bodySmall),
      ),
    );
  }
}
