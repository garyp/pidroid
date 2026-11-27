import 'package:a2ui_flutter/a2ui_flutter.dart';
import 'package:a2ui_flutter/basic_catalog.dart';
// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

/// The PiDroid catalog: the v1.0 basic catalog, under its own id, with `Image`, `Video` and
/// `AudioPlayer` replaced by placeholders that load nothing (spec §7.3: no network from the
/// renderer; egress-backed media arrive in 1d). `openUrl` is unset, so it always fails.
CatalogImplementation pidroidCatalog() {
  final basic = basicCatalog();
  final replaced = <String, IconData>{
    'Image': Icons.broken_image_outlined,
    'Video': Icons.videocam_off_outlined,
    'AudioPlayer': Icons.music_off_outlined,
  };
  return CatalogImplementation(
    id: basic.id,
    components: [
      for (final c in basic.components.values)
        if (replaced[c.name] case final icon?)
          ComponentImplementation(
            name: c.name,
            schema: c.schema,
            allowedParents: c.allowedParents,
            allowedChildren: c.allowedChildren,
            builder: (context, node, props, buildChild) {
              if ((props.string('url') ?? '').isEmpty) {
                return const SizedBox.shrink();
              }
              final description = props.string('description') ?? '';
              return MediaPlaceholder(
                icon: icon,
                label: description.isEmpty ? c.name : description,
              );
            },
          )
        else
          c,
    ],
    functions: basic.functions.values.toList(),
    schemaId: basic.schemaId,
    title: basic.title,
    description: basic.description,
    protocolVersion: basic.protocolVersion,
    instructions: basic.instructions,
    definitions: basic.definitions,
  );
}

/// What a surface's media shows in place of a remote URL: a grey box with an icon and the
/// component's description (or its name).
class MediaPlaceholder extends StatelessWidget {
  const MediaPlaceholder({super.key, required this.icon, required this.label});

  final IconData icon;
  final String label;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Container(
      padding: const EdgeInsets.all(8),
      decoration: BoxDecoration(
        color: scheme.surfaceContainerHighest,
        borderRadius: BorderRadius.circular(4),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Icon(icon, size: 20, color: scheme.onSurfaceVariant),
          const SizedBox(width: 8),
          Flexible(
            child: Text(
              label,
              style: TextStyle(color: scheme.onSurfaceVariant),
            ),
          ),
        ],
      ),
    );
  }
}
