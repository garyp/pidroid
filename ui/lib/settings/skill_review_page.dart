import 'package:material_ui/material_ui.dart';

import '../agent_frame.dart';
import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import '../trusted/diff_screen.dart';
import '../trusted/diff_text.dart';
import '../trusted/review_card.dart'
    show CutInstall, cutInstallAgain, unreadableInstallLabel, unreadableNote;
import '../trusted/skill_text.dart';
import 'settings_page.dart';

/// The review screen of Settings → Skills (plan 2d Task 5, owner answers 1 and 2): a skill
/// Rust staged ([Gateway.reviewSkill] or [Gateway.importSkill]) with the name and description
/// Rust parsed, its `SKILL.md` as plain text ([SkillTextPreview]) and every file with its size. **Turn on**
/// ([Gateway.approveSkill]) records exactly these files; **Not now** leaves it as it is. Pops
/// `true` once it is on.
///
/// A fetched update shows the start of its diff from the installed files, and **Show all** opens
/// the rest ([DiffScreen]). When some files cannot be shown, the yes button reads "Install
/// without seeing N files" and needs a second tap ([CutInstall]).
///
/// The name, description, `SKILL.md` and paths come from the skill's files (anyone who could
/// write them, the agent included), so the text sits in [AgentContentFrame]s and is never
/// Markdown; the chrome (headings, notes, buttons) is the app's own.
class SkillReviewPage extends StatefulWidget {
  const SkillReviewPage({
    super.key,
    required this.gateway,
    required this.host,
    required this.review,
    this.imported = false,
  });

  final Gateway gateway;

  /// Holds the overlay shield while the diff screen shows.
  final Host host;
  final UiSkillReview review;

  /// From an archive (Import): Turn on writes its files, replacing any already there.
  final bool imported;

  @override
  State<SkillReviewPage> createState() => _SkillReviewPageState();
}

class _SkillReviewPageState extends State<SkillReviewPage>
    with CutInstall<SkillReviewPage> {
  bool _busy = false;
  String? _error;

  /// The files left out of the diff: the review's, until the diff screen has been open.
  late int _unreadable = widget.review.diffUnreadable.toInt();

  Future<void> _turnOn() async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await widget.gateway.approveSkill(widget.review.id);
      if (mounted) Navigator.of(context).pop(true);
    } catch (e) {
      if (mounted) setState(() => _error = errorText(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  /// The whole diff, as of the digest the review was made with. A file left out of it can be compared again there, so
  /// the count is read again afterwards.
  Future<void> _openDiff() async {
    final r = widget.review;
    final of = UiDiffOf(kind: 'skill_import', id: r.id);
    await Navigator.of(context).push(
      MaterialPageRoute<void>(
        builder: (_) => DiffScreen(
          of: of,
          digest: r.diffDigest,
          title: r.name,
          gateway: widget.gateway,
          host: widget.host,
        ),
      ),
    );
    if (!mounted) return;
    try {
      final unreadable = (await widget.gateway.diffSummary(of)).unreadable;
      if (mounted && unreadable.toInt() != _unreadable) {
        setState(() {
          cancelConfirm();
          _unreadable = unreadable.toInt();
        });
      }
    } on UiError catch (_) {
      // The review is gone or replaced: Turn on says so.
    }
  }

  @override
  Widget build(BuildContext context) {
    final r = widget.review;
    final theme = Theme.of(context);
    // `user/<dir>`: Rust checked `<dir>` (letters, digits, `.`, `_`, `-`).
    final dir = r.key.substring(r.key.indexOf('/') + 1);
    final scripts = r.scripts.toInt();
    final rows = r.diffRows.toInt();
    final unreadable = _unreadable;
    return SectionScaffold(
      title: 'Review skill',
      body: Column(
        children: [
          Expanded(
            child: ListView(
              padding: const EdgeInsets.all(16),
              children: [
                AgentContentFrame(
                  capped: false,
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      Text(r.name, style: theme.textTheme.titleMedium),
                      Text(r.description),
                    ],
                  ),
                ),
                const SizedBox(height: 8),
                if (widget.imported && r.replaces)
                  Text(
                    'Turning it on replaces your skill in /files/skills/$dir.',
                  ),
                if (scripts > 0)
                  Text('Has scripts PiDroid cannot run ($scripts)'),
                if (r.origin case final o?) SkillOriginView(o),
                if (r.diffDigest.isNotEmpty) ...[
                  const SizedBox(height: 16),
                  Text(
                    'Changes from what you have',
                    style: theme.textTheme.titleSmall,
                  ),
                  const SizedBox(height: 4),
                  AgentContentFrame(
                    key: const ValueKey('skill-review-changes'),
                    capped: false,
                    child: rows == 0
                        ? const Text('No files differ.')
                        // Left to right whatever the app's direction: a right-to-left character in the files cannot
                        // reorder the lines around it.
                        : Directionality(
                            textDirection: TextDirection.ltr,
                            child: DiffText.rows(r.preview),
                          ),
                  ),
                  if (rows > r.preview.length || r.diffUnreadable.toInt() > 0)
                    Align(
                      alignment: AlignmentDirectional.centerStart,
                      child: TextButton(
                        onPressed: _openDiff,
                        child: Text(
                          rows > r.preview.length
                              ? 'Show all ($rows lines)'
                              : 'Show all',
                        ),
                      ),
                    ),
                  if (unreadable > 0) Text(unreadableNote(unreadable)),
                ],
                const SizedBox(height: 16),
                Text('SKILL.md', style: theme.textTheme.titleSmall),
                const SizedBox(height: 4),
                SkillTextPreview(
                  preview: r.skillMd,
                  of: UiDiffOf(
                    kind: 'skill_import',
                    id: r.id,
                    path: 'SKILL.md',
                  ),
                  title: r.name,
                  gateway: widget.gateway,
                  host: widget.host,
                ),
                const SizedBox(height: 16),
                Text('Files', style: theme.textTheme.titleSmall),
                const SizedBox(height: 4),
                AgentContentFrame(
                  key: const ValueKey('skill-review-files'),
                  capped: false,
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      for (final f in r.files)
                        ListTile(
                          dense: true,
                          contentPadding: EdgeInsets.zero,
                          title: Text(f.path),
                          trailing: Text('${f.bytes} bytes'),
                        ),
                    ],
                  ),
                ),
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
              children: [
                TextButton(
                  onPressed: _busy
                      ? null
                      : () => Navigator.of(context).pop(false),
                  child: const Text('Not now'),
                ),
                const SizedBox(width: 8),
                // Flexible: "Install without seeing N files" may not fit beside Not now.
                Flexible(
                  child: FilledButton(
                    onPressed: _busy
                        ? null
                        : () =>
                              tapInstall(cut: unreadable > 0, install: _turnOn),
                    child: Text(
                      confirming
                          ? cutInstallAgain
                          : unreadable > 0
                          ? unreadableInstallLabel(unreadable)
                          : 'Turn on',
                    ),
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

/// Where a skill came from: the repository, ref and folder you typed, and the commit fetched.
/// The text comes from outside PiDroid, so it sits in an [AgentContentFrame].
class SkillOriginView extends StatelessWidget {
  const SkillOriginView(this.origin, {super.key});

  final UiSkillOrigin origin;

  @override
  Widget build(BuildContext context) {
    final commit = origin.commit.length > 12
        ? origin.commit.substring(0, 12)
        : origin.commit;
    final ref = origin.reference.isEmpty ? 'default branch' : origin.reference;
    final version = commit.isEmpty
        ? 'Edited since it was fetched ($ref)'
        : '${origin.kind == 'commit' ? 'Commit' : ref} at $commit';
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 4),
      child: AgentContentFrame(
        capped: false,
        child: Text(
          [
            'From ${origin.url}',
            if (origin.folder.isNotEmpty) 'Folder ${origin.folder}',
            version,
          ].join('\n'),
        ),
      ),
    );
  }
}
