import 'package:flutter_markdown_plus/flutter_markdown_plus.dart';
import 'package:material_ui/material_ui.dart';

/// Markdown that never touches the network (spec §7.3): an image is a grey box with its
/// alt text and a broken-image icon, and a link is styled but inert (opening links is 1d's
/// `device:intents.open`). Everything the agent writes, and the user's own text, renders
/// through this.
///
/// With [plainLinks] (inside A2UI surfaces), a link is only its text: unstyled and with no
/// tap target, as upstream's `conformance/adapter/markdown_subset.yaml` expects
/// (`link_rendered_as_text_without_target`). A builder for `a` stops flutter_markdown_plus
/// from making a link recognizer (`builder.dart` `visitElementBefore`), and returning no
/// widget keeps the link's text.
///
/// flutter_markdown_plus builds on Flutter's built-in Material library, a separate one from
/// material_ui: the bridge gives it the nearest [Theme]'s colours and text styles.
class SafeMarkdown extends StatelessWidget {
  const SafeMarkdown(
    this.data, {
    super.key,
    this.selectable = true,
    this.plainLinks = false,
  });

  final String data;
  final bool selectable;
  final bool plainLinks;

  @override
  Widget build(BuildContext context) {
    // ignore: deprecated_member_use
    return MaterialUiCompatibilityBridge(
      child: MarkdownBody(
        data: data,
        selectable: selectable,
        imageBuilder: (uri, title, alt) => _ImagePlaceholder(alt: alt),
        onTapLink: (text, href, title) {},
        // The link style merges over the paragraph's, so a link styled as a paragraph looks
        // like the text around it.
        styleSheet: plainLinks
            ? MarkdownStyleSheet(a: Theme.of(context).textTheme.bodyMedium)
            : null,
        builders: plainLinks ? {'a': _PlainLink()} : const {},
      ),
    );
  }
}

/// Leaves a link's children (its text) as they are.
class _PlainLink extends MarkdownElementBuilder {}

class _ImagePlaceholder extends StatelessWidget {
  const _ImagePlaceholder({required this.alt});

  final String? alt;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final alt = this.alt;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
      decoration: BoxDecoration(
        color: scheme.surfaceContainerHighest,
        borderRadius: BorderRadius.circular(4),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Icon(
            Icons.broken_image_outlined,
            size: 18,
            color: scheme.onSurfaceVariant,
            semanticLabel: alt == null || alt.isEmpty
                ? 'Image not loaded'
                : null,
          ),
          if (alt != null && alt.isNotEmpty) ...[
            const SizedBox(width: 6),
            Flexible(
              child: Text(
                alt,
                style: TextStyle(color: scheme.onSurfaceVariant),
              ),
            ),
          ],
        ],
      ),
    );
  }
}
