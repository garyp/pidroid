import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../safe_markdown.dart';
import 'settings_page.dart';

/// The bundled copy of `docs/CHANGELOG.md` (`scripts/gen-notices.mjs` keeps it current).
const changelogAsset = 'assets/about/changelog.md';

/// What changed in each version, newest first, rendered with [SafeMarkdown] (links inert).
/// Settings → About opens it, and so does the first launch after an update.
class WhatsNewPage extends StatelessWidget {
  const WhatsNewPage({super.key, this.bundle});

  /// The asset bundle; [rootBundle] when null.
  final AssetBundle? bundle;

  @override
  Widget build(BuildContext context) => SectionScaffold(
    title: "What's new",
    body: FutureBuilder<String>(
      future: (bundle ?? rootBundle).loadString(changelogAsset),
      builder: (context, snap) {
        if (snap.hasError) {
          return Padding(
            padding: const EdgeInsets.all(16),
            child: ErrorLine("What's new could not be read: ${snap.error}"),
          );
        }
        final text = snap.data;
        if (text == null) {
          return const Center(child: CircularProgressIndicator());
        }
        return SingleChildScrollView(
          padding: const EdgeInsets.all(16),
          child: SafeMarkdown(text),
        );
      },
    ),
  );
}
