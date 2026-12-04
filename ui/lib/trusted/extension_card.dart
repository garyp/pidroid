// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../agent_frame.dart';
import '../gateway/gateway.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import 'trusted_frame.dart';

/// Source-change lines shown before **Show all**.
const collapsedDiffLines = 40;

/// The install card of an extension proposal (plan 2a Task 9; spec §7.10 step 3), drawn in
/// a [TrustedFrame]. Rust built every field from the staged snapshot; the strings the
/// extension supplied (its description, file paths, capability values, the source diff) are
/// shown as untrusted plain text: no Markdown, no links. Its only actions are **Install** and
/// **Reject**, which answer this proposal's id through the trusted
/// [Gateway.answerExtensionProposal]; a double tap sends one call.
class ExtensionCard extends StatefulWidget {
  const ExtensionCard({
    super.key,
    required this.proposal,
    required this.gateway,
  });

  final UiExtensionProposal proposal;
  final Gateway gateway;

  @override
  State<ExtensionCard> createState() => _ExtensionCardState();
}

class _ExtensionCardState extends State<ExtensionCard> {
  /// An answer is in flight or was given; both buttons stay disabled.
  bool _busy = false;
  bool _showAll = false;
  String? _error;

  @override
  void didUpdateWidget(ExtensionCard old) {
    super.didUpdateWidget(old);
    if (old.proposal.id != widget.proposal.id) {
      _busy = false;
      _showAll = false;
      _error = null;
    }
  }

  Future<void> _answer(bool install) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await widget.gateway.answerExtensionProposal(widget.proposal.id, install);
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
    final title = switch (p.previous) {
      final previous? => 'Update ${p.name} $previous → ${p.version}?',
      null => 'Install ${p.name} ${p.version}?',
    };
    final lines = p.diff.split('\n');
    final collapsed = !_showAll && lines.length > collapsedDiffLines;
    final diff = collapsed ? lines.take(collapsedDiffLines).join('\n') : p.diff;
    final truncated = p.diffTruncated.toInt();
    final cut = [
      for (final k in p.skills)
        if (!k.shownInFull) k,
    ];
    return TrustedFrame(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          SelectionArea(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Text(title, style: theme.textTheme.titleSmall),
                if (p.description case final says?) ...[
                  const SizedBox(height: 12),
                  Text('The extension says', style: label),
                  const SizedBox(height: 4),
                  // The extension's own words, set apart (plain text, never Markdown).
                  DecoratedBox(
                    key: const ValueKey('extension-says'),
                    decoration: BoxDecoration(
                      color: scheme.surfaceContainerHighest,
                      border: BorderDirectional(
                        start: BorderSide(color: scheme.outline, width: 3),
                      ),
                    ),
                    child: Padding(
                      padding: const EdgeInsets.fromLTRB(12, 8, 8, 8),
                      child: Text(
                        says,
                        style: body?.copyWith(fontStyle: FontStyle.italic),
                      ),
                    ),
                  ),
                ],
                const SizedBox(height: 12),
                Text('Capabilities', style: label),
                const SizedBox(height: 4),
                if (p.capabilities.isEmpty) Text('None', style: body),
                for (final c in p.capabilities)
                  Text(
                    '${_marker(c.change)} ${c.tool}: ${c.request}',
                    style: body,
                  ),
                const SizedBox(height: 12),
                Text('Files: ${p.files.length}', style: body),
                const SizedBox(height: 12),
                Text('Source changes', style: label),
                const SizedBox(height: 4),
                // Left to right whatever the app's direction: a right-to-left character in the
                // source cannot reorder the lines around it.
                Directionality(
                  textDirection: TextDirection.ltr,
                  child: Text(
                    diff,
                    key: const ValueKey('extension-diff'),
                    style: mono,
                  ),
                ),
              ],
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
          if (p.skills.isNotEmpty || p.skillNotes.isNotEmpty)
            SelectionArea(
              child: Column(
                key: const ValueKey('extension-skills'),
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  const SizedBox(height: 12),
                  Text('Skills', style: label),
                  const SizedBox(height: 4),
                  // Names, descriptions and notes come from the extension's files: plain
                  // text in agent frames. Only the app's own wording sits outside them.
                  if (p.skills.isNotEmpty)
                    AgentContentFrame(
                      key: const ValueKey('extension-skill-list'),
                      capped: false,
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          for (final k in p.skills)
                            Text('${k.name}: ${k.description}', style: body),
                        ],
                      ),
                    ),
                  if (p.skills.isNotEmpty) ...[
                    const SizedBox(height: 4),
                    Text(
                      cut.isEmpty
                          ? 'Installing adds these skills. Their files are shown above.'
                          : 'Installing adds these skills.',
                      style: body,
                    ),
                  ],
                  if (cut.isNotEmpty) ...[
                    const SizedBox(height: 4),
                    Text(
                      'Too long to show here; review these in Settings → Skills '
                      'after installing:',
                      style: body,
                    ),
                    AgentContentFrame(
                      key: const ValueKey('extension-skill-cut'),
                      capped: false,
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          for (final k in cut) Text(k.name, style: body),
                        ],
                      ),
                    ),
                  ],
                  if (p.skillNotes.isNotEmpty) ...[
                    const SizedBox(height: 4),
                    Text('Left out', style: body),
                    AgentContentFrame(
                      key: const ValueKey('extension-skill-notes'),
                      capped: false,
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          for (final note in p.skillNotes)
                            Text(note, style: body),
                        ],
                      ),
                    ),
                  ],
                ],
              ),
            ),
          const SizedBox(height: 12),
          SelectionArea(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Text('Tests: ${p.tests}', style: body),
                Text('Digest: ${p.digest12}', style: mono),
              ],
            ),
          ),
          if (_error case final error?) ...[
            const SizedBox(height: 8),
            Text(error, style: body?.copyWith(color: scheme.error)),
          ],
          const SizedBox(height: 12),
          Row(
            mainAxisAlignment: MainAxisAlignment.end,
            children: [
              OutlinedButton(
                onPressed: _busy ? null : () => _answer(false),
                child: const Text('Reject'),
              ),
              const SizedBox(width: 8),
              FilledButton(
                onPressed: _busy ? null : () => _answer(true),
                child: const Text('Install'),
              ),
            ],
          ),
        ],
      ),
    );
  }

  /// A capability declaration's change from the previous version: `+` added, `−` removed,
  /// a space when it is the same.
  static String _marker(String change) => switch (change) {
    'added' => '+',
    'removed' => '−',
    _ => ' ',
  };
}
