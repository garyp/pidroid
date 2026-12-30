import 'diff_text.dart';

import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import '../agent_frame.dart';
import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import 'arming.dart';
import 'diff_screen.dart';
import 'review_card.dart'
    show CutInstall, cutInstallAgain, unreadableInstallLabel, unreadableNote;
import 'skill_text.dart';
import 'trusted_frame.dart';

/// The Inbox card of a skill the agent proposed (`propose_skill`, plan 2d Task 6), drawn in a
/// [TrustedFrame]. Rust staged a snapshot of the draft and built every field from it. The title
/// and buttons are the app's own (the name passed the Agent Skills name rule in Rust); the
/// description, `SKILL.md`, file paths and the diff come from the skill's files, which the agent
/// wrote, so they sit in [AgentContentFrame]s as plain text: no Markdown, no links. Nothing on the
/// card scrolls on its own; `SKILL.md` is a [SkillTextPreview]; a new skill's diff is of its other
/// files. **Add** (or
/// **Update**) and **Dismiss** answer this proposal's id through the trusted
/// [Gateway.answerSkillProposal]; a double tap sends one call.
///
/// The buttons are armed ([ArmedButtons]), and the card holds the overlay shield
/// ([CardShield]) on [host] while it is on screen. The card shows the start of the diff;
/// **Show all** opens the rest ([DiffScreen]). When some files cannot be shown, the install button
/// reads "Install without seeing N files" and needs a second tap ([CutInstall]).
class SkillCard extends StatefulWidget {
  const SkillCard({
    super.key,
    required this.proposal,
    required this.gateway,
    required this.host,
  });

  final UiSkillProposal proposal;
  final Gateway gateway;

  /// Holds the overlay shield while the card shows.
  final Host host;

  @override
  State<SkillCard> createState() => _SkillCardState();
}

class _SkillCardState extends State<SkillCard> with CutInstall<SkillCard> {
  /// An answer is in flight or was given; both buttons stay disabled.
  bool _busy = false;
  String? _error;

  /// What the card shows, as Rust staged it ([ArmedButtons.contentKey]).
  static String _contentKey(UiSkillProposal p) => jsonEncode([
    p.id,
    p.name,
    p.description,
    [p.skillMd.text, p.skillMd.more, p.skillMd.digest],
    [
      for (final f in p.files) [f.path, f.bytes.toString()],
    ],
    [
      for (final l in p.preview) [l.kind, l.text, l.continued],
    ],
    p.diffRows.toString(),
    p.diffDigest,
    p.diffUnreadable.toString(),
    p.scripts.toString(),
    p.replaces,
  ]);

  @override
  void didUpdateWidget(SkillCard old) {
    super.didUpdateWidget(old);
    if (old.proposal.id != widget.proposal.id) {
      _busy = false;
      _error = null;
    }
    if (_contentKey(old.proposal) != _contentKey(widget.proposal)) {
      cancelConfirm();
    }
  }

  Future<void> _answer(bool add) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await widget.gateway.answerSkillProposal(widget.proposal.id, add);
      // Answered: the card leaves when the proposal leaves the Inbox.
    } on UiError catch (e) {
      if (!mounted) return;
      setState(() {
        _busy = false;
        _error = e.message;
      });
    }
  }

  /// The whole diff, as of the digest the card was built with.
  void _openDiff(String title) {
    final p = widget.proposal;
    Navigator.of(context).push(
      MaterialPageRoute<void>(
        builder: (_) => DiffScreen(
          of: UiDiffOf(kind: 'skill_proposal', id: p.id),
          digest: p.diffDigest,
          title: title,
          gateway: widget.gateway,
          host: widget.host,
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final p = widget.proposal;
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final label = theme.textTheme.labelMedium?.copyWith(
      color: scheme.onSurfaceVariant,
    );
    final body = theme.textTheme.bodyMedium;
    final mono = body?.copyWith(fontFamily: 'monospace');
    final title = p.replaces
        ? 'Update skill ${p.name}?'
        : 'Add skill ${p.name}?';
    final scripts = p.scripts.toInt();
    final rows = p.diffRows.toInt();
    final unreadable = p.diffUnreadable.toInt();
    return ArmedButtons(
      shieldHost: widget.host,
      contentKey: _contentKey(p),
      armsAtEnd: true,
      builder: (context, armed, _) => TrustedFrame(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(title, style: theme.textTheme.titleSmall),
            const SizedBox(height: 12),
            Text('The skill says', style: label),
            const SizedBox(height: 4),
            AgentContentFrame(
              key: const ValueKey('skill-description'),
              capped: false,
              child: Text(p.description, style: body),
            ),
            if (scripts > 0) ...[
              const SizedBox(height: 8),
              Text('Has scripts PiDroid cannot run ($scripts)', style: body),
            ],
            const SizedBox(height: 12),
            Text('SKILL.md', style: label),
            const SizedBox(height: 4),
            SelectionArea(
              child: SkillTextPreview(
                key: const ValueKey('skill-md'),
                preview: p.skillMd,
                of: UiDiffOf(
                  kind: 'skill_proposal',
                  id: p.id,
                  path: 'SKILL.md',
                ),
                title: title,
                gateway: widget.gateway,
                host: widget.host,
                style: body,
              ),
            ),
            const SizedBox(height: 12),
            Text('Files: ${p.files.length}', style: label),
            const SizedBox(height: 4),
            AgentContentFrame(
              key: const ValueKey('skill-files'),
              capped: false,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  for (final f in p.files)
                    Text('${f.path}  ${f.bytes} bytes', style: mono),
                ],
              ),
            ),
            // A new skill's diff leaves out SKILL.md, shown above, so it may have no row at all.
            if (p.replaces || rows > 0) ...[
              const SizedBox(height: 12),
              Text(p.replaces ? 'Changes' : 'New files', style: label),
              const SizedBox(height: 4),
              AgentContentFrame(
                key: const ValueKey('skill-diff-frame'),
                capped: false,
                child: SelectionArea(
                  // Left to right whatever the app's direction: a right-to-left character in the
                  // files cannot reorder the lines around it.
                  child: Directionality(
                    textDirection: TextDirection.ltr,
                    child: DiffText.rows(
                      p.preview,
                      textKey: const ValueKey('skill-diff'),
                    ),
                  ),
                ),
              ),
            ],
            // With files not shown, the screen may still make them: a diff there was no room to store is made when
            // it is asked for.
            if (rows > p.preview.length || unreadable > 0)
              Align(
                alignment: AlignmentDirectional.centerStart,
                child: TextButton(
                  onPressed: () => _openDiff(title),
                  child: Text(
                    rows > p.preview.length
                        ? 'Show all ($rows lines)'
                        : 'Show all',
                  ),
                ),
              ),
            if (unreadable > 0) Text(unreadableNote(unreadable), style: body),
            if (_error case final error?) ...[
              const SizedBox(height: 8),
              Text(error, style: body?.copyWith(color: scheme.error)),
            ],
            const SizedBox(height: 12),
            // Wraps: "Install without seeing N files" may not fit beside Dismiss.
            Wrap(
              alignment: WrapAlignment.end,
              spacing: 8,
              runSpacing: 8,
              children: [
                OutlinedButton(
                  onPressed: !armed || _busy ? null : () => _answer(false),
                  child: const Text('Dismiss'),
                ),
                FilledButton(
                  onPressed: !armed || _busy
                      ? null
                      : () => tapInstall(
                          cut: unreadable > 0,
                          install: () => _answer(true),
                        ),
                  child: Text(
                    confirming
                        ? cutInstallAgain
                        : unreadable > 0
                        ? unreadableInstallLabel(unreadable)
                        : (p.replaces ? 'Update' : 'Add'),
                  ),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}
