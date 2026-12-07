import 'dart:convert';

// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../agent_frame.dart';
import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import 'arming.dart';
import 'extension_card.dart'
    show CutInstall, collapsedDiffLines, cutInstallAgain, cutInstallLabel;
import 'shield.dart';
import 'trusted_frame.dart';

/// The Inbox card of a skill the agent proposed (`propose_skill`, plan 2d Task 6), drawn in a
/// [TrustedFrame]. Rust staged a snapshot of the draft and built every field from it. The title
/// and buttons are the app's own (the name passed the Agent Skills name rule in Rust); the
/// description, `SKILL.md`, file paths and the diff come from the skill's files, which the agent
/// wrote, so they sit in [AgentContentFrame]s as plain text: no Markdown, no links. **Add** (or
/// **Update**) and **Dismiss** answer this proposal's id through the trusted
/// [Gateway.answerSkillProposal]; a double tap sends one call.
///
/// The buttons are armed ([ArmedButtons]), and the card holds the overlay shield
/// ([CardShield]) on [host] while it is in the tree. When Rust cut lines of the diff, the
/// install button reads "Install without seeing N lines" and needs a second tap
/// ([CutInstall]).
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
  bool _showAll = false;
  String? _error;

  /// What the card shows, as Rust staged it ([ArmedButtons.contentKey]).
  static String _contentKey(UiSkillProposal p) => jsonEncode([
    p.id,
    p.name,
    p.description,
    p.skillMd,
    p.skillMdMoreBytes.toString(),
    [
      for (final f in p.files) [f.path, f.bytes.toString()],
    ],
    p.diffFromCurrent,
    p.diffTruncated.toString(),
    p.scripts.toString(),
    p.replaces,
  ]);

  @override
  void initState() {
    super.initState();
    CardShield.acquire(widget.host);
  }

  @override
  void dispose() {
    CardShield.release(widget.host);
    super.dispose();
  }

  @override
  void didUpdateWidget(SkillCard old) {
    super.didUpdateWidget(old);
    if (old.host != widget.host) {
      CardShield.acquire(widget.host);
      CardShield.release(old.host);
    }
    if (old.proposal.id != widget.proposal.id) {
      _busy = false;
      _showAll = false;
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
    final more = p.skillMdMoreBytes.toInt();
    final scripts = p.scripts.toInt();
    final lines = p.diffFromCurrent.split('\n');
    final collapsed = !_showAll && lines.length > collapsedDiffLines;
    final diff = collapsed
        ? lines.take(collapsedDiffLines).join('\n')
        : p.diffFromCurrent;
    final truncated = p.diffTruncated.toInt();
    return ArmedButtons(
      contentKey: _contentKey(p),
      builder: (context, armed) => TrustedFrame(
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
            AgentContentFrame(
              key: const ValueKey('skill-md'),
              child: SelectionArea(child: Text(p.skillMd, style: body)),
            ),
            if (more > 0) Text('$more more bytes not shown', style: body),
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
            const SizedBox(height: 12),
            Text(p.replaces ? 'Changes' : 'New files', style: label),
            const SizedBox(height: 4),
            AgentContentFrame(
              key: const ValueKey('skill-diff-frame'),
              child: SelectionArea(
                // Left to right whatever the app's direction: a right-to-left character in the
                // files cannot reorder the lines around it.
                child: Directionality(
                  textDirection: TextDirection.ltr,
                  child: Text(
                    diff,
                    key: const ValueKey('skill-diff'),
                    style: mono,
                  ),
                ),
              ),
            ),
            if (collapsed)
              Align(
                alignment: AlignmentDirectional.centerStart,
                child: TextButton(
                  onPressed: () => setState(() => _showAll = true),
                  child: Text('Show all (${lines.length} lines)'),
                ),
              ),
            if (truncated > 0)
              Text('$truncated more lines not shown', style: body),
            if (_error case final error?) ...[
              const SizedBox(height: 8),
              Text(error, style: body?.copyWith(color: scheme.error)),
            ],
            const SizedBox(height: 12),
            // Wraps: "Install without seeing N lines" may not fit beside Dismiss.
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
                          cut: truncated > 0,
                          install: () => _answer(true),
                        ),
                  child: Text(
                    truncated == 0
                        ? (p.replaces ? 'Update' : 'Add')
                        : confirming
                        ? cutInstallAgain
                        : cutInstallLabel(truncated),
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
