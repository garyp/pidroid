import 'diff_text.dart';

import 'dart:async';
import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import '../agent_frame.dart';
import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import 'arming.dart';
import 'trusted_frame.dart';

/// What an install card says about the trust an install takes.
const trustWarning =
    'Install only code you trust. PiDroid refuses a call an extension changes '
    'after you approve it, but that does not stop an extension written to '
    'deceive PiDroid.';

/// Source-change lines shown before **Show all**.
const collapsedDiffLines = 40;

/// How long the second tap of an install with a cut diff may wait (W14).
const cutInstallConfirm = Duration(seconds: 5);

/// The install button's text while Rust cut [truncated] lines of the diff (W14, Copy).
String cutInstallLabel(int truncated) =>
    'Install without seeing $truncated lines';

/// The install button's text after its first tap, until [cutInstallConfirm] passes.
const cutInstallAgain = 'Tap again to install';

/// The two-tap install of a cut diff (W14): the first tap only arms a confirm state, and a
/// second tap at least [Arming.delay] later and within [cutInstallConfirm] answers; a quicker
/// second tap (a habitual double tap) is ignored. Mixed into the extension and skill cards.
mixin CutInstall<T extends StatefulWidget> on State<T> {
  Timer? _confirmTimer;

  /// Until [Arming.delay] after the first tap: a second tap is ignored.
  Timer? _gapTimer;

  /// The first tap was given; the next one, within [cutInstallConfirm], installs.
  bool get confirming => _confirmTimer != null;

  /// A tap on the install button: with a cut diff, the first tap arms [confirming].
  void tapInstall({required bool cut, required void Function() install}) {
    // Too soon after the first tap: a double tap, not a second look.
    if (confirming && _gapTimer != null) return;
    if (!cut || confirming) {
      cancelConfirm();
      install();
      return;
    }
    setState(() {
      _gapTimer = Timer(Arming.delay, () => _gapTimer = null);
      _confirmTimer = Timer(cutInstallConfirm, () {
        if (mounted) setState(() => _confirmTimer = null);
      });
    });
  }

  void cancelConfirm() {
    _confirmTimer?.cancel();
    _confirmTimer = null;
    _gapTimer?.cancel();
    _gapTimer = null;
  }

  @override
  void dispose() {
    cancelConfirm();
    super.dispose();
  }
}

/// The install card of an extension proposal (plan 2a Task 9; spec §7.10 step 3), drawn in
/// a [TrustedFrame]. Rust built every field from the staged snapshot; the strings the
/// extension supplied (its description, file paths, capability values, the source diff) are
/// shown as untrusted plain text: no Markdown, no links. Its only actions are **Install** and
/// **Reject**, which answer this proposal's id through the trusted
/// [Gateway.answerExtensionProposal]; a double tap sends one call.
///
/// The buttons are armed ([ArmedButtons]), and the card holds the overlay shield
/// ([CardShield]) on [host] while it is on screen. When Rust cut lines of the diff, Install
/// reads "Install without seeing N lines" and needs a second tap ([CutInstall]).
class ExtensionCard extends StatefulWidget {
  const ExtensionCard({
    super.key,
    required this.proposal,
    required this.gateway,
    required this.host,
    this.held = false,
  });

  final UiExtensionProposal proposal;
  final Gateway gateway;

  /// Holds the overlay shield while the card shows.
  final Host host;

  /// The card may still move under a finger (a reply is streaming below it in a conversation):
  /// its buttons stay disabled, and arm again once it ends.
  final bool held;

  @override
  State<ExtensionCard> createState() => _ExtensionCardState();
}

class _ExtensionCardState extends State<ExtensionCard>
    with CutInstall<ExtensionCard> {
  /// An answer is in flight or was given; both buttons stay disabled.
  bool _busy = false;
  bool _showAll = false;
  String? _error;

  /// What the card shows, as Rust staged it ([ArmedButtons.contentKey]).
  static String _contentKey(UiExtensionProposal p) => jsonEncode([
    p.id,
    p.name,
    p.version,
    p.previous,
    p.description,
    p.digest12,
    [
      for (final c in p.capabilities) [c.tool, c.request, c.change],
    ],
    [
      for (final m in p.providers) [m.change, ...m.lines],
      for (final m in p.secrets) [m.change, ...m.lines],
    ],
    [
      for (final f in p.files) [f.path, f.bytes.toString()],
    ],
    p.diff,
    p.diffTruncated.toString(),
    p.tests,
    [
      for (final k in p.skills) [k.name, k.description, k.shownInFull],
    ],
    p.skillNotes,
  ]);

  @override
  void didUpdateWidget(ExtensionCard old) {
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
    return ArmedButtons(
      shieldHost: widget.host,
      contentKey: (widget.held, _contentKey(p)),
      armsAtEnd: true,
      builder: (context, armed, _) => TrustedFrame(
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
                    Text(_capability(c), style: body),
                  if (p.providers.isNotEmpty) ...[
                    const SizedBox(height: 12),
                    Text('Model providers', style: label),
                    const SizedBox(height: 4),
                    // Rust wrote the lines; the names and hosts in them are the extension's,
                    // cleaned: plain text in the card's body style.
                    Column(
                      key: const ValueKey('extension-providers'),
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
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
                  ],
                  if (p.secrets.isNotEmpty) ...[
                    const SizedBox(height: 12),
                    Text('Secrets', style: label),
                    const SizedBox(height: 4),
                    // Rust wrote the lines; the labels and hosts in them are the extension's,
                    // cleaned: plain text in the card's body style.
                    Column(
                      key: const ValueKey('extension-secrets'),
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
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
                  ],
                  const SizedBox(height: 12),
                  Text('Files: ${p.files.length}', style: body),
                  const SizedBox(height: 12),
                  Text('Source changes', style: label),
                  const SizedBox(height: 4),
                  // Left to right whatever the app's direction: a right-to-left character in the
                  // source cannot reorder the lines around it.
                  Directionality(
                    textDirection: TextDirection.ltr,
                    child: DiffText(
                      unifiedDiffLines(diff),
                      textKey: const ValueKey('extension-diff'),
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
                  const SizedBox(height: 12),
                  Text(
                    trustWarning,
                    style: body?.copyWith(fontWeight: FontWeight.w600),
                  ),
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
                  onPressed: !armed || widget.held || _busy
                      ? null
                      : () => _answer(false),
                  child: const Text('Reject'),
                ),
                FilledButton(
                  onPressed: !armed || widget.held || _busy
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

  static String _capability(UiCapabilityChange c) =>
      '${_marker(c.change)} ${c.tool}: ${c.request}';

  /// A capability declaration's change from the previous version: `+` added, `−` removed,
  /// a space when it is the same.
  static String _marker(String change) => switch (change) {
    'added' => '+',
    'removed' => '−',
    _ => ' ',
  };
}
