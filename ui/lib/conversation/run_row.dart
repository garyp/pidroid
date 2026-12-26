import 'package:material_ui/material_ui.dart';

import '../agent_frame.dart';
import '../src/rust/ui/api/types.dart';
import 'tool_view.dart' show oneLine;

/// How an extension run's row reads its state: [waiting] while one of its approval cards
/// is pending, [running] while its run has not ended, then [failed] or [stopped] if it ended
/// so, else [done].
enum RunRowStatus { running, waiting, failed, stopped, done }

/// The status of run [run]: its pending cards ([approvals]) first, then whether Rust still
/// holds the run ([liveRuns], `UiSlots.liveRuns`), then how it ended ([UiRunRow.outcome]).
RunRowStatus runRowStatus(
  UiRunRow run,
  List<UiApproval> approvals,
  List<String> liveRuns,
) {
  if (approvals.isNotEmpty) return RunRowStatus.waiting;
  if (liveRuns.contains(run.taskId)) return RunRowStatus.running;
  return switch (run.outcome) {
    UiRunOutcome.failed => RunRowStatus.failed,
    UiRunOutcome.stopped => RunRowStatus.stopped,
    null => RunRowStatus.done,
  };
}

/// The words of [status] on the row.
String runStatusText(RunRowStatus status) => switch (status) {
  RunRowStatus.running => 'Running',
  RunRowStatus.waiting => 'Waiting for approval',
  RunRowStatus.failed => 'Failed',
  RunRowStatus.stopped => 'Stopped',
  RunRowStatus.done => 'Done',
};

/// The row's headline: `Ran /<label> · <ext>` for a command ([label] is the `/` sheet's
/// label, `/review:1` and `/review:2` when two extensions share the name; `/<command>` when
/// the sheet does not list it), `Action <name> · <ext>` for a tap on the extension's surface.
/// Every field comes from the run's `pidroid.ext-run` transcript entry, which runtime code
/// writes and Rust only caps in length: it is runtime-reported and advisory (spec §3), so the
/// row shows it inside an [AgentContentFrame].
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
    // The icon and the status words are PiDroid's; the headline and args are what the runtime
    // wrote, so they sit in the agent box. Failed and Stopped rest on the runtime's report:
    // it can mark a run so, but cannot make a failed one read Done.
    return Card(
      margin: EdgeInsets.zero,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(12, 8, 12, 8),
        child: Row(
          children: [
            Icon(
              run.command == null ? Icons.touch_app_outlined : Icons.terminal,
            ),
            const SizedBox(width: 12),
            Expanded(
              child: AgentContentFrame(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      runHeadline(run, label: label),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                    if (args.isNotEmpty)
                      Text(
                        args,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: theme.textTheme.bodySmall,
                      ),
                  ],
                ),
              ),
            ),
            const SizedBox(width: 12),
            Text(runStatusText(status), style: theme.textTheme.bodySmall),
          ],
        ),
      ),
    );
  }
}
