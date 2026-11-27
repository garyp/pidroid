// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_markdown_plus/flutter_markdown_plus.dart';

/// Markdown that never touches the network (spec §7.3): an image is a grey box with its
/// alt text and a broken-image icon, and a link is styled but inert (opening links is 1d's
/// `device:intents.open`). Everything the agent writes, and the user's own text, renders
/// through this.
class SafeMarkdown extends StatelessWidget {
  const SafeMarkdown(this.data, {super.key, this.selectable = true});

  final String data;
  final bool selectable;

  @override
  Widget build(BuildContext context) => MarkdownBody(
    data: data,
    selectable: selectable,
    imageBuilder: (uri, title, alt) => _ImagePlaceholder(alt: alt),
    onTapLink: (text, href, title) {},
  );
}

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
