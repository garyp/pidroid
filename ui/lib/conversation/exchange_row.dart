import 'package:material_ui/material_ui.dart';

import '../agent_frame.dart';
import '../safe_markdown.dart';
import '../src/rust/ui/api/types.dart';
import 'user_bubble.dart';

/// Under a question the user dismissed.
const dismissedLine = 'You dismissed the question.';

/// A question a tool asked, in the assistant's place, and under it the user's answer as their
/// own bubble, or [dismissedLine].
///
/// The question is Markdown, as in the dialog, and is drawn as the assistant's replies are
/// ([SafeMarkdown]). Whoever asked is named above it when that is more than the assistant, so
/// an extension's words do not pass for the assistant's own. The answer is plain text, and a
/// label is one line, apart from its value, so that it cannot pass for a line of the answer.
class ExchangeRow extends StatelessWidget {
  const ExchangeRow({super.key, required this.exchange});

  final UiExchange exchange;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (exchange.asker case final asker?)
          Align(
            alignment: AlignmentDirectional.centerStart,
            child: SenderMark(
              icon: Icons.extension_outlined,
              label: '$asker asks',
            ),
          ),
        AgentContentFrame(
          capped: false,
          child: SafeMarkdown(exchange.question),
        ),
        const SizedBox(height: 8),
        if (exchange.answer case final answer?)
          UserBubble(child: _Answer(answer))
        else
          Text(
            dismissedLine,
            textAlign: TextAlign.center,
            style: theme.textTheme.bodySmall,
          ),
      ],
    );
  }
}

class _Answer extends StatelessWidget {
  const _Answer(this.answer);

  final UiExchangeAnswer answer;

  @override
  Widget build(BuildContext context) {
    final styles = Theme.of(context).textTheme;
    final parts = [
      for (final UiExchangeField(:label, :value) in answer.fields)
        Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            if (label != null)
              Text(
                label.replaceAll(RegExp(r'\s+'), ' '),
                style: styles.labelSmall,
              ),
            SelectableText(value, style: styles.bodyMedium),
          ],
        ),
      if (answer.button case final button?)
        SelectableText(button, style: styles.bodyMedium),
    ];
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      spacing: 8,
      children: parts,
    );
  }
}
