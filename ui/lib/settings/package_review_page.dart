import 'package:material_ui/material_ui.dart';

import '../agent_frame.dart';
import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api/types.dart';
import '../trusted/skill_text.dart';
import 'settings_page.dart';

/// The review screen of a Pi package (plan 2f Task 8; spec "Pi package import → Review
/// screen"): 2d's `SkillReviewPage` grown to a list. A header names the package, then each
/// skill as the 2d review shows one (name, description, `SKILL.md`, every file), each
/// prompt (name and text), both texts as a [SkillTextPreview], and the items Rust skipped with its reasons. **Import**
/// ([Gateway.approvePackage]) writes exactly the staged items; each then shows `Imported` or
/// `Failed: <reason>` and the buttons become **Done**. **Not now** leaves everything as it is.
/// Pops `true` after an Import, `false` otherwise.
///
/// Every string but the screen's own labels comes from the package (its `package.json` and
/// files, cleaned by Rust but still anyone's text), so each sits in an [AgentContentFrame] as
/// plain text, never Markdown; the package's name is not in the app bar. A failure reason is
/// Rust's text, but it can name the package's item, so it is framed too.
class PackageReviewPage extends StatefulWidget {
  const PackageReviewPage({
    super.key,
    required this.gateway,
    required this.host,
    required this.review,
  });

  final Gateway gateway;

  /// Holds the overlay shield while a whole text shows.
  final Host host;
  final UiPackageReview review;

  @override
  State<PackageReviewPage> createState() => _PackageReviewPageState();
}

class _PackageReviewPageState extends State<PackageReviewPage> {
  bool _busy = false;
  String? _error;

  /// After Import: each item's result by `<kind>:<name>` (Rust writes one per staged item).
  Map<String, UiImportResult>? _results;

  Future<void> _import() async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final results = await widget.gateway.approvePackage(widget.review.id);
      if (mounted) {
        setState(
          () => _results = {for (final r in results) '${r.kind}:${r.name}': r},
        );
      }
    } catch (e) {
      if (mounted) setState(() => _error = errorText(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  /// The result line of item [kind]/[name], once Import ran.
  Widget? _result(String kind, String name) {
    final r = _results?['$kind:$name'];
    if (r == null) return null;
    final error = r.error;
    if (error == null) {
      return const Padding(
        padding: EdgeInsets.only(top: 4),
        child: Text('Imported'),
      );
    }
    return Padding(
      padding: const EdgeInsets.only(top: 4),
      child: AgentContentFrame(
        capped: false,
        child: Text(
          'Failed: $error',
          style: TextStyle(color: Theme.of(context).colorScheme.error),
        ),
      ),
    );
  }

  Widget _text(UiTextPreview text, String path, String title) =>
      SkillTextPreview(
        preview: text,
        of: UiDiffOf(kind: 'package_import', id: widget.review.id, path: path),
        title: title,
        gateway: widget.gateway,
        host: widget.host,
        // Import takes the fetched files with it.
        openable: _results == null,
      );

  Widget _skill(UiPackageSkill s) {
    final theme = Theme.of(context);
    return Card(
      key: ValueKey('package-skill:${s.name}'),
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            AgentContentFrame(
              capped: false,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Text(s.name, style: theme.textTheme.titleMedium),
                  Text(s.description),
                ],
              ),
            ),
            const SizedBox(height: 12),
            Text('SKILL.md', style: theme.textTheme.titleSmall),
            const SizedBox(height: 4),
            _text(s.skillMd, 'skills/${s.name}', 'SKILL.md'),
            const SizedBox(height: 12),
            Text('Files', style: theme.textTheme.titleSmall),
            const SizedBox(height: 4),
            AgentContentFrame(
              capped: false,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  for (final f in s.files)
                    ListTile(
                      dense: true,
                      contentPadding: EdgeInsets.zero,
                      title: Text(f.path),
                      trailing: Text('${f.bytes} bytes'),
                    ),
                ],
              ),
            ),
            ?_result('skill', s.name),
          ],
        ),
      ),
    );
  }

  Widget _prompt(UiPackagePrompt p) {
    final theme = Theme.of(context);
    return Card(
      key: ValueKey('package-prompt:${p.name}'),
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            AgentContentFrame(
              capped: false,
              child: Text(p.name, style: theme.textTheme.titleMedium),
            ),
            const SizedBox(height: 8),
            _text(p.text, 'prompts/${p.name}', 'Prompt'),
            ?_result('prompt', p.name),
          ],
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final r = widget.review;
    final theme = Theme.of(context);
    final done = _results != null;
    Widget heading(String text) => Padding(
      padding: const EdgeInsets.only(top: 16, bottom: 4),
      child: Text(text, style: theme.textTheme.titleSmall),
    );
    return SectionScaffold(
      title: 'Import package',
      body: Column(
        children: [
          Expanded(
            child: ListView(
              padding: const EdgeInsets.all(16),
              children: [
                const Text('Import from'),
                const SizedBox(height: 4),
                AgentContentFrame(
                  capped: false,
                  child: Text(
                    '${r.name} ${r.version}',
                    style: theme.textTheme.titleMedium,
                  ),
                ),
                if (r.ignoredParts) ...[
                  const SizedBox(height: 8),
                  const Text(
                    'This package also has extensions or themes. PiDroid imports only its skills and prompts.',
                  ),
                ],
                if (r.skills.isNotEmpty) ...[
                  heading('Skills'),
                  for (final s in r.skills) _skill(s),
                ],
                if (r.prompts.isNotEmpty) ...[
                  heading('Prompts'),
                  for (final p in r.prompts) _prompt(p),
                ],
                if (r.skipped.isNotEmpty) ...[
                  heading('Skipped'),
                  AgentContentFrame(
                    capped: false,
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        for (final s in r.skipped)
                          ListTile(
                            dense: true,
                            contentPadding: EdgeInsets.zero,
                            title: Text(s.item),
                            subtitle: Text(s.reason),
                          ),
                      ],
                    ),
                  ),
                ],
              ],
            ),
          ),
          if (_error case final e?)
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 16),
              child: ErrorLine(e),
            ),
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 0, 16, 16),
            child: Row(
              mainAxisAlignment: MainAxisAlignment.end,
              children: done
                  ? [
                      FilledButton(
                        onPressed: () => Navigator.of(context).pop(true),
                        child: const Text('Done'),
                      ),
                    ]
                  : [
                      TextButton(
                        onPressed: _busy
                            ? null
                            : () => Navigator.of(context).pop(false),
                        child: const Text('Not now'),
                      ),
                      const SizedBox(width: 8),
                      FilledButton(
                        onPressed: _busy ? null : _import,
                        child: const Text('Import'),
                      ),
                    ],
            ),
          ),
        ],
      ),
    );
  }
}
