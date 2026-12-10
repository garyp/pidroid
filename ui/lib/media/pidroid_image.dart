import 'dart:io';
import 'dart:math' as math;

// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../gateway/gateway.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';

/// Whether [raw] passes the basic catalog's media URL rules
/// (`catalogs/basic/v1/basic_catalog_implementation_guide.md`, "Media URLs (Image, Video,
/// AudioPlayer)"), checked as upstream's reference `sanitizeMediaUrl` checks them
/// (`typescript/core/web_core/src/common/sanitize_media_url.ts` on a2ui main, 2026-11-26;
/// a2ui_flutter 0.6.0 has none): trimmed; only `http:`/`https:` written as `scheme://host`,
/// `data:` and relative paths (a PiDroid file path such as `/files/a.png` is one); never
/// `//host`, counting `\` as `/` and ignoring tab, CR and LF. Only the first characters are
/// looked at, so a long `data:` URL costs nothing. False: render nothing, with no error.
bool acceptableMediaUrl(String raw) {
  final url = trimMediaUrl(raw);
  if (url.isEmpty) return false;
  final head = url
      .substring(0, math.min(url.length, 64))
      .replaceAll(RegExp('[\t\n\r]'), '')
      .replaceAll(r'\', '/');
  if (head.startsWith('//')) return false;
  final scheme = RegExp(r'^([A-Za-z][A-Za-z0-9+.\-]*):')
      .firstMatch(head)
      ?.group(1)
      ?.toLowerCase();
  return switch (scheme) {
    null => true,
    'data' => url.substring(0, 5).toLowerCase() == 'data:',
    'http' || 'https' => RegExp(
      r'^https?://[^/\\?#\s]',
      caseSensitive: false,
    ).hasMatch(url),
    _ => false,
  };
}

/// [raw] without leading and trailing whitespace and control characters (the rules' first step).
String trimMediaUrl(String raw) =>
    raw.replaceAll(RegExp(r'^[\u0000- \u007f]+|[\u0000- \u007f]+$'), '');

/// The placeholder text for a source Rust did not stage (exact copy, Task 15).
String mediaPlaceholderText(String src, Object error) {
  if (error is UiError) {
    if (error.code == 'refused') {
      // Rust names a refused `net` request by its origin (`https://host[:port]`), an `fs`
      // one by its VFS path.
      final named = error.message;
      if (named.startsWith('http')) {
        return 'Not allowed to load media from $named. Allow it in the Inbox.';
      }
      return '$src is not readable.';
    }
    if (error.code == 'limit') return 'Too large to show.';
  }
  return "Can't show this media.";
}

/// A grey box with [text]: what a media component shows when its source was not staged. In a
/// box too narrow for the text (an `icon` or `avatar` image) only the icon shows, labelled
/// with the text for accessibility.
class MediaPlaceholder extends StatelessWidget {
  const MediaPlaceholder({super.key, required this.text, this.icon});

  final String text;
  final IconData? icon;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final glyph = Icon(
      icon ?? Icons.broken_image_outlined,
      size: 20,
      color: scheme.onSurfaceVariant,
    );
    return LayoutBuilder(
      builder: (context, constraints) {
        if (constraints.maxWidth < 100) {
          return Semantics(
            label: text,
            child: Center(child: glyph),
          );
        }
        return Container(
          padding: const EdgeInsets.all(8),
          decoration: BoxDecoration(
            color: scheme.surfaceContainerHighest,
            borderRadius: BorderRadius.circular(4),
          ),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              glyph,
              const SizedBox(width: 8),
              Flexible(
                child: Text(
                  text,
                  style: TextStyle(color: scheme.onSurfaceVariant),
                ),
              ),
            ],
          ),
        );
      },
    );
  }
}

/// The basic `Image` for PiDroid: Rust stages [src] (`Gateway.media`: a PiDroid file path or
/// an `http(s)` or `data:` URL, read or fetched under the user's grants, then decoded and
/// encoded again as PNG or JPEG of at most 2048 px a side by the isolated converter), and
/// this shows the staged file with [Image.file]. Flutter fetches nothing and never decodes
/// the agent's bytes. A source the media URL rules refuse ([acceptableMediaUrl]) renders
/// nothing and calls no gateway method; one Rust refuses shows [MediaPlaceholder].
///
/// The layout is upstream's (`a2ui_flutter-0.5.0/lib/src/catalog/basic/image.dart`,
/// `buildImage`): [variant] `icon` 24 square, `avatar` 40 round, `smallFeature` at most 100
/// wide, `largeFeature` at most 400 high, `header` 200 high; [fit] by name, default `fill`
/// (`cover` for `header`); [description] labels it.
class PidroidImage extends StatefulWidget {
  const PidroidImage({
    super.key,
    required this.src,
    required this.gateway,
    this.description,
    this.fit,
    this.variant,
  });

  final String src;
  final Gateway gateway;
  final String? description;
  final String? fit;
  final String? variant;

  @override
  State<PidroidImage> createState() => _PidroidImageState();
}

class _PidroidImageState extends State<PidroidImage> {
  Future<UiMedia>? _staged;

  @override
  void initState() {
    super.initState();
    _stage();
  }

  @override
  void didUpdateWidget(PidroidImage old) {
    super.didUpdateWidget(old);
    if (old.src != widget.src || old.gateway != widget.gateway) _stage();
  }

  void _stage() {
    _staged = acceptableMediaUrl(widget.src)
        ? widget.gateway.media(trimMediaUrl(widget.src), UiMediaKind.image)
        : null;
  }

  @override
  Widget build(BuildContext context) {
    final staged = _staged;
    if (staged == null) return const SizedBox.shrink();
    final description = widget.description ?? '';
    final variant = widget.variant;
    final fit =
        BoxFit.values.asNameMap()[widget.fit] ??
        (variant == 'header' ? BoxFit.cover : BoxFit.fill);
    final Widget broken = description.isEmpty
        ? const Icon(Icons.broken_image)
        : Semantics(
            image: true,
            label: description,
            child: const Icon(Icons.broken_image),
          );
    final image = FutureBuilder<UiMedia>(
      future: staged,
      builder: (context, snap) {
        if (snap.hasError) {
          return MediaPlaceholder(
            text: mediaPlaceholderText(widget.src, snap.error!),
          );
        }
        final media = snap.data;
        if (media == null) return const SizedBox.shrink();
        return LayoutBuilder(
          builder: (context, constraints) {
            // Decoded at most at twice the laid-out width (and never over 2048 px, the
            // converter's own cap), so even a large staged image is not decoded at full size.
            final width = constraints.maxWidth;
            final cacheWidth = width.isFinite
                ? math.max(1, math.min(2048, (2 * width).ceil()))
                : 2048;
            return Image.file(
              File(media.path),
              fit: fit,
              cacheWidth: cacheWidth,
              semanticLabel: description,
              excludeFromSemantics: description.isEmpty,
              errorBuilder: (context, error, stackTrace) => broken,
            );
          },
        );
      },
    );
    return switch (variant) {
      'icon' => _atStart(SizedBox.square(dimension: 24, child: image)),
      'avatar' => _atStart(
        SizedBox.square(dimension: 40, child: ClipOval(child: image)),
      ),
      'smallFeature' => _atStart(
        ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 100),
          child: image,
        ),
      ),
      'largeFeature' => ConstrainedBox(
        constraints: const BoxConstraints(maxHeight: 400),
        child: image,
      ),
      'header' => SizedBox(height: 200, child: image),
      _ => image,
    };
  }
}

/// Keeps [child]'s own size, at the start, inside tight constraints (upstream's `_atStart`).
Widget _atStart(Widget child) => Align(
  alignment: AlignmentDirectional.topStart,
  widthFactor: 1,
  heightFactor: 1,
  child: child,
);
