import 'package:material_ui/material_ui.dart';

import '../agent_frame.dart';
import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api/types.dart';
import 'diff_screen.dart';

/// The most lines a [SkillTextPreview] draws.
const skillTextPreviewLines = 12;

/// The start of a skill's or prompt's text in an [AgentContentFrame]: plain text, never
/// Markdown, at most [skillTextPreviewLines] lines, with no scrolling of its own, so a swipe over
/// it moves the page. **Show all** stands under it when something is cut and opens the whole text,
/// paged ([DiffScreen]).
class SkillTextPreview extends StatelessWidget {
  const SkillTextPreview({
    super.key,
    required this.preview,
    required this.of,
    required this.title,
    required this.gateway,
    required this.host,
    this.style,
    this.openable = true,
  });

  final UiTextPreview preview;

  /// The whole text, as [Gateway.diffChunk] pages it.
  final UiDiffOf of;

  /// Over the whole text.
  final String title;
  final Gateway gateway;

  /// Holds the overlay shield while the whole text shows.
  final Host host;
  final TextStyle? style;

  /// Whether the whole text can still be read; without it there is no **Show all**.
  final bool openable;

  void _open(BuildContext context) => Navigator.of(context).push(
    MaterialPageRoute<void>(
      builder: (_) => DiffScreen(
        of: of,
        digest: preview.digest,
        title: title,
        gateway: gateway,
        host: host,
      ),
    ),
  );

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) {
      // Measured as [Text] draws it, with the system's bold and spacing settings, or text could
      // be cut with no button under it.
      final defaults = DefaultTextStyle.of(context);
      var drawn = defaults.style.merge(style);
      if (MediaQuery.boldTextOf(context)) {
        drawn = drawn.merge(const TextStyle(fontWeight: FontWeight.bold));
      }
      drawn = drawn.copyWith(
        height: MediaQuery.maybeLineHeightScaleFactorOverrideOf(context),
        letterSpacing: MediaQuery.maybeLetterSpacingOverrideOf(context),
        wordSpacing: MediaQuery.maybeWordSpacingOverrideOf(context),
      );
      final painter =
          TextPainter(
            text: TextSpan(text: preview.text, style: drawn),
            textDirection: TextDirection.ltr,
            textScaler: MediaQuery.textScalerOf(context),
            locale: Localizations.maybeLocaleOf(context),
            textWidthBasis: defaults.textWidthBasis,
            textHeightBehavior:
                defaults.textHeightBehavior ??
                DefaultTextHeightBehavior.maybeOf(context),
            maxLines: skillTextPreviewLines,
          )..layout(
            maxWidth:
                constraints.maxWidth -
                AgentContentFrame.defaultPadding.horizontal,
          );
      final cut = preview.more || painter.didExceedMaxLines;
      painter.dispose();
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          AgentContentFrame(
            capped: false,
            child: Text(
              preview.text,
              style: style,
              // As the whole text is shown: a right-to-left character cannot reorder the lines
              // around it.
              textDirection: TextDirection.ltr,
              maxLines: skillTextPreviewLines,
              overflow: TextOverflow.ellipsis,
            ),
          ),
          if (cut && openable)
            Align(
              alignment: AlignmentDirectional.centerStart,
              child: TextButton(
                onPressed: () => _open(context),
                child: const Text('Show all'),
              ),
            ),
        ],
      );
    },
  );
}
