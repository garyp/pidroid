import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import '../agent_frame.dart';
import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import 'arming.dart';
import 'extension_card.dart';
import 'trusted_frame.dart';

/// The approval card of a change to PiDroid's own source, drawn in a
/// [TrustedFrame]. Rust built every field from the staged proposal and its passed build and
/// smoke tests; a change that failed either never gets a card. The agent's description, the
/// file paths and the diff are shown as untrusted plain text: no Markdown, no links, in an
/// [AgentContentFrame] or a left-to-right diff block. There is no fingerprint on this card.
///
/// Its only actions are **Install** and **Reject**, which answer this proposal's id through the
/// trusted [Gateway.answerSourceProposal]. The buttons are armed ([ArmedButtons]) and the card
/// holds the overlay shield on [host] while it shows, as the extension card does; Install with a
/// diff Rust cut reads "Install without seeing N lines" and needs a second tap ([CutInstall]).
/// A double tap sends one answer.
class SourceCard extends StatefulWidget {
  const SourceCard({
    super.key,
    required this.proposal,
    required this.gateway,
    required this.host,
  });

  final UiSourceProposal proposal;
  final Gateway gateway;

  /// Holds the overlay shield while the card shows.
  final Host host;

  @override
  State<SourceCard> createState() => _SourceCardState();
}

class _SourceCardState extends State<SourceCard> with CutInstall<SourceCard> {
  /// An answer is in flight or was given; both buttons stay disabled.
  bool _busy = false;
  bool _showAll = false;
  String? _error;

  /// What the card shows, as Rust staged it ([ArmedButtons.contentKey]).
  static String _contentKey(UiSourceProposal p) => jsonEncode([
    p.id,
    p.description,
    [
      for (final f in p.files)
        [f.path, f.bytes.toString(), f.baseHash12, f.status],
    ],
    [
      for (final l in p.diff) [l.kind, l.text],
    ],
    p.truncated.toString(),
    p.buildOk,
    [
      for (final s in p.smoke) [s.name, s.ok, s.detail],
    ],
    p.appliesWhenIdle,
    [
      for (final m in p.providers) [m.change, ...m.lines],
      for (final m in p.secrets) [m.change, ...m.lines],
    ],
    p.fromCommit,
    p.commit,
    p.messages,
    p.outsideSrc.toString(),
    p.leftOut,
    p.leftOutWaiting,
  ]);

  @override
  void didUpdateWidget(SourceCard old) {
    super.didUpdateWidget(old);
    if (old.proposal.id != widget.proposal.id) {
      _busy = false;
      _showAll = false;
      _error = null;
    }
    if (_contentKey(old.proposal) != _contentKey(widget.proposal)) {
      cancelConfirm();
    }
  }

  Future<void> _answer(bool install) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    // Held before the await: the card may be gone when the refusal arrives (Rust drops it), and the text must
    // still reach the user, outside the card.
    final messenger = ScaffoldMessenger.maybeOf(context);
    try {
      await widget.gateway.answerSourceProposal(widget.proposal.id, install);
      // Answered: the card leaves when the proposal leaves the Inbox.
    } on UiError catch (e) {
      messenger?.showSnackBar(SnackBar(content: Text(e.message)));
      if (!mounted) return;
      setState(() {
        _busy = false;
        _error = e.message;
      });
    }
  }

  /// Rust's per-file line: where the file comes from, as the APK has it.
  static String _fileLine(UiSourceFile f, String commit) {
    final apk = commit.isEmpty ? 'APK' : 'APK $commit';
    return switch (f.status) {
      'new' =>
        f.baseHash12.isEmpty
            ? '${f.path}: new file'
            : '${f.path}: new file (the APK has ${f.baseHash12})',
      'deleted' => '${f.path}: deleted (was ${f.baseHash12} in the $apk)',
      _ => '${f.path}: edited from ${f.baseHash12} ($apk)',
    };
  }

  static TextStyle? _diffStyle(UiDiffLine l, TextStyle? mono, ColorScheme c) =>
      switch (l.kind) {
        'added' => mono?.copyWith(color: c.primary),
        'removed' => mono?.copyWith(color: c.error),
        'header' => mono?.copyWith(fontWeight: FontWeight.bold),
        'hunk' => mono?.copyWith(color: c.onSurfaceVariant),
        _ => mono,
      };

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
    final truncated = p.truncated.toInt();
    final collapsed = !_showAll && p.diff.length > collapsedDiffLines;
    final shown = collapsed ? p.diff.take(collapsedDiffLines) : p.diff;
    return ArmedButtons(
      shieldHost: widget.host,
      contentKey: _contentKey(p),
      armsAtEnd: true,
      builder: (context, armed, _) => TrustedFrame(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            SelectionArea(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Text(
                    'Change PiDroid itself?',
                    style: theme.textTheme.titleSmall,
                  ),
                  const SizedBox(height: 12),
                  Text('The assistant says', style: label),
                  const SizedBox(height: 4),
                  // The agent's own words, set apart (plain text, never Markdown).
                  AgentContentFrame(
                    key: const ValueKey('source-says'),
                    capped: false,
                    child: Text(p.description, style: body),
                  ),
                  if (p.leftOut case final earlier?) ...[
                    const SizedBox(height: 12),
                    Text(
                      key: const ValueKey('source-left-out'),
                      p.leftOutWaiting
                          ? "This doesn't build on your earlier change below, which is still waiting to be checked after the update. Installing this one stops that check, and whatever of it isn't in this one is left out."
                          : "This doesn't build on your installed change below. Installing this one replaces it, and whatever of it isn't in this one is lost.",
                      style: body?.copyWith(color: scheme.error),
                    ),
                    const SizedBox(height: 4),
                    // What the assistant called that change.
                    AgentContentFrame(
                      key: const ValueKey('source-left-out-change'),
                      capped: false,
                      child: Text(earlier, style: body),
                    ),
                  ],
                  const SizedBox(height: 12),
                  Text('Commit ${p.commit}', style: label),
                  if (p.messages.isNotEmpty) ...[
                    const SizedBox(height: 4),
                    // Commit messages are the agent's words: plain text, set apart.
                    AgentContentFrame(
                      key: const ValueKey('source-messages'),
                      capped: false,
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          for (final m in p.messages)
                            Text('\u2022 $m', style: body),
                        ],
                      ),
                    ),
                  ],
                  const SizedBox(height: 12),
                  Text('Files: ${p.files.length}', style: label),
                  const SizedBox(height: 4),
                  AgentContentFrame(
                    key: const ValueKey('source-files'),
                    capped: false,
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        for (final f in p.files)
                          Text(_fileLine(f, p.fromCommit), style: body),
                      ],
                    ),
                  ),
                  if (p.outsideSrc > 0) ...[
                    const SizedBox(height: 4),
                    Text(
                      key: const ValueKey('source-outside'),
                      p.outsideSrc == 1
                          ? "1 other file in this commit isn't installed on the phone."
                          : "${p.outsideSrc} other files in this commit aren't installed on the phone.",
                      style: body,
                    ),
                  ],
                  const SizedBox(height: 12),
                  Text('Changes against what runs now', style: label),
                  const SizedBox(height: 4),
                  // Left to right whatever the app's direction: a right-to-left character in
                  // the source cannot reorder the lines around it.
                  Directionality(
                    textDirection: TextDirection.ltr,
                    child: Column(
                      key: const ValueKey('source-diff'),
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        for (final l in shown)
                          Text(l.text, style: _diffStyle(l, mono, scheme)),
                      ],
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
                  child: Text('Show all (${p.diff.length} lines)'),
                ),
              ),
            if (truncated > 0)
              Text('$truncated more lines not shown or cut short', style: body),
            if (p.providers.isNotEmpty)
              SelectionArea(
                child: Column(
                  key: const ValueKey('source-providers'),
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    const SizedBox(height: 12),
                    Text('Model providers', style: label),
                    const SizedBox(height: 4),
                    // Rust wrote the lines; names and hosts in them come from the edited
                    // source, cleaned: plain text.
                    for (final m in p.providers) ...[
                      for (final (i, line) in m.lines.indexed)
                        Text(
                          line,
                          style: i == 0
                              ? body?.copyWith(fontWeight: FontWeight.w600)
                              : body,
                        ),
                      const SizedBox(height: 6),
                    ],
                  ],
                ),
              ),
            if (p.secrets.isNotEmpty)
              SelectionArea(
                child: Column(
                  key: const ValueKey('source-secrets'),
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    const SizedBox(height: 12),
                    Text('Secrets', style: label),
                    const SizedBox(height: 4),
                    // Rust wrote the lines; labels and hosts in them come from the edited
                    // source, cleaned: plain text.
                    for (final m in p.secrets) ...[
                      for (final (i, line) in m.lines.indexed)
                        Text(
                          line,
                          style: i == 0
                              ? body?.copyWith(fontWeight: FontWeight.w600)
                              : body,
                        ),
                      const SizedBox(height: 6),
                    ],
                  ],
                ),
              ),
            const SizedBox(height: 12),
            SelectionArea(
              child: Column(
                key: const ValueKey('source-checks'),
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Text('Checks', style: label),
                  const SizedBox(height: 4),
                  Text(
                    p.buildOk ? 'Build: passed' : 'Build: failed',
                    style: body,
                  ),
                  for (final s in p.smoke)
                    // The step's detail comes from running the agent's code: plain text in a frame.
                    Text(
                      s.ok ? '${s.name}: passed' : '${s.name}: failed',
                      style: body,
                    ),
                  for (final s in p.smoke)
                    if (s.detail.isNotEmpty && !s.ok)
                      AgentContentFrame(
                        capped: false,
                        child: Text('${s.name}: ${s.detail}', style: body),
                      ),
                  const SizedBox(height: 8),
                  if (p.appliesWhenIdle)
                    Text('Applies when the agent is idle', style: body),
                ],
              ),
            ),
            if (_error case final error?) ...[
              const SizedBox(height: 8),
              Text(error, style: body?.copyWith(color: scheme.error)),
            ],
            const SizedBox(height: 12),
            // Wraps: "Install without seeing N lines" may not fit beside Reject.
            Wrap(
              alignment: WrapAlignment.end,
              spacing: 8,
              runSpacing: 8,
              children: [
                OutlinedButton(
                  onPressed: !armed || _busy ? null : () => _answer(false),
                  child: const Text('Reject'),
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
                        ? 'Install'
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
