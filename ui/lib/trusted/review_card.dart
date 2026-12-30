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
import 'diff_screen.dart';
import 'trusted_frame.dart';

/// Diff lines shown before **Show all**.
const collapsedDiffLines = 40;

/// How long the second tap of an install with a cut diff may wait.
const cutInstallConfirm = Duration(seconds: 5);

/// The install button's text while Rust cut [truncated] lines of the diff .
String cutInstallLabel(int truncated) =>
    'Install without seeing $truncated lines';

/// The install button's text after its first tap, until [cutInstallConfirm] passes.
const cutInstallAgain = 'Tap again to install';

/// "1 file" or "3 files".
String _files(int n) => n == 1 ? '1 file' : '$n files';

/// The line under the diff while [unreadable] changed files are not in it.
String unreadableNote(int unreadable) => "${_files(unreadable)} can't be shown";

/// The install button's text while [unreadable] changed files are not in the diff.
String unreadableInstallLabel(int unreadable) =>
    'Install without seeing ${_files(unreadable)}';

/// What the yes button reads while the review is being applied.
const applyingLabel = 'Installing…';

/// The line of a card that took the place of an earlier proposal.
const replacedNote = 'This replaces an earlier proposal.';

/// The two-tap install of a cut diff: the first tap only arms a confirm state, and a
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

/// Opens the packages a review's section folds away.
const showAllPackages = 'Show all packages';

/// The card of a review (reviewed-change design, section 4.2), drawn in a [TrustedFrame]. Rust
/// built every field from its own snapshot and wrote every label; strings the proposer supplied
/// (what it says about itself, names, the source diff) are shown as untrusted plain text: no
/// Markdown, no links. Its only actions are the yes button (**Install**, or **Try again**) and
/// **Dismiss**, which answer this review's id through the trusted [Gateway.answerAsk]; a
/// double tap sends one call. A review that cannot be applied offers **Dismiss** alone. One being
/// applied says what it is doing and, while it can be stopped, offers **Stop** ([Gateway.stopReview])
/// in place of **Dismiss**.
///
/// The buttons are armed ([ArmedButtons]), and the card holds the overlay shield
/// ([CardShield]) on [host] while it is on screen. The card shows the start of the source
/// diff; **Show all** opens the rest ([DiffScreen]). When some changed files cannot be shown,
/// the yes button reads "Install without seeing N files" and needs a second tap ([CutInstall]).
class ReviewCard extends StatefulWidget {
  const ReviewCard({
    super.key,
    required this.review,
    required this.gateway,
    required this.host,
    this.held = false,
  });

  final UiReview review;
  final Gateway gateway;

  /// Holds the overlay shield while the card shows.
  final Host host;

  /// The card may still move under a finger (a reply is streaming below it in a conversation):
  /// its buttons stay disabled, and arm again once it ends.
  final bool held;

  @override
  State<ReviewCard> createState() => _ReviewCardState();
}

class _ReviewCardState extends State<ReviewCard> with CutInstall<ReviewCard> {
  /// An answer is in flight or was given; both buttons stay disabled until the review changes.
  bool _busy = false;
  String? _error;

  /// Stop was tapped for the install under way.
  bool _stopping = false;

  /// The keys of the folded sections the user has opened.
  final _open = <String>{};

  static List<Object?> _sections(List<UiReviewSection> sections) => [
    for (final s in sections)
      [
        s.title,
        s.summary,
        for (final l in s.lines) [l.text, l.strong, l.framed],
        for (final l in s.folded) l.text,
        s.foldedAt,
      ],
  ];

  /// What the card shows, as Rust built it ([ArmedButtons.contentKey]).
  static String _contentKey(UiReview p) => jsonEncode([
    p.id,
    p.cardDigest,
    p.asks,
    p.title,
    p.says,
    _sections(p.sections),
    [
      for (final l in p.preview) [l.kind, l.text, l.continued],
    ],
    p.diffRows.toString(),
    p.diffDigest,
    p.diffUnreadable.toString(),
    _sections(p.notes),
    p.warning,
    p.acceptLabel,
    p.reason,
    p.canRetry,
    p.blocked,
    p.applying,
    p.canStop,
    p.replaced,
    p.attempt.toString(),
  ]);

  @override
  void didUpdateWidget(ReviewCard old) {
    super.didUpdateWidget(old);
    if (old.review.id != widget.review.id) {
      _error = null;
      _open.clear();
    }
    if (_contentKey(old.review) != _contentKey(widget.review)) {
      // A review that changed (one that failed to apply is waiting again) can be answered.
      _busy = false;
      _stopping = false;
      cancelConfirm();
    }
  }

  Future<void> _answer(bool accept) async {
    if (_busy) return;
    final ownCodeInstall = accept && widget.review.kind == 'source';
    setState(() {
      _busy = true;
      _error = null;
    });
    // Held before the await: Rust can drop the card as it refuses the answer, and the text must
    // still reach the user, outside the card.
    final messenger = ScaffoldMessenger.maybeOf(context);
    try {
      await widget.gateway.answerReview(widget.review, accept);
      // Answered: the card shows the outcome, or leaves with the review.
    } on UiError catch (e) {
      // Rust drops an own-code card when it refuses its install, before or after the refusal gets
      // here: the snack bar keeps the text readable either way.
      if (!mounted || ownCodeInstall) {
        messenger?.showSnackBar(SnackBar(content: Text(e.message)));
      }
      if (!mounted) return;
      setState(() {
        _busy = false;
        _error = e.message;
      });
    }
  }

  Future<void> _stop() async {
    if (_stopping) return;
    setState(() => _stopping = true);
    try {
      await widget.gateway.stopReview(widget.review.id);
    } on UiError catch (e) {
      if (!mounted) return;
      setState(() {
        _stopping = false;
        _error = e.message;
      });
    }
  }

  /// The whole diff, as of the digest the card was built with.
  void _openDiff() {
    final p = widget.review;
    Navigator.of(context).push(
      MaterialPageRoute<void>(
        builder: (_) => DiffScreen(
          of: UiDiffOf(kind: 'review', id: p.id),
          digest: p.diffDigest,
          title: p.title,
          gateway: widget.gateway,
          host: widget.host,
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final p = widget.review;
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final label = theme.textTheme.labelMedium?.copyWith(
      color: scheme.onSurfaceVariant,
    );
    final body = theme.textTheme.bodyMedium;
    final failed = body?.copyWith(color: scheme.error);
    final rows = p.diffRows.toInt();
    final unreadable = p.diffUnreadable.toInt();
    final off = widget.held || _busy || p.applying;
    final accept = p.applying
        ? applyingLabel
        : confirming
        ? cutInstallAgain
        : p.canRetry
        ? 'Try again'
        : unreadable > 0
        ? unreadableInstallLabel(unreadable)
        : p.acceptLabel;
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
                  // [TrustedFrame]'s title is who asks ([UiReview.asks]).
                  Text(p.title, style: theme.textTheme.titleSmall),
                  if (p.replaced) Text(replacedNote, style: body),
                  if (p.progress case final progress?)
                    Text(progress, style: body),
                  if (p.reason case final reason?) ...[
                    const SizedBox(height: 8),
                    Text(
                      reason,
                      key: const ValueKey('review-reason'),
                      style: failed,
                    ),
                  ],
                  if (p.says case final says?) ...[
                    const SizedBox(height: 12),
                    Text(p.saysLabel, style: label),
                    const SizedBox(height: 4),
                    // The proposer's own words, set apart (plain text, never Markdown).
                    DecoratedBox(
                      key: const ValueKey('review-says'),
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
                  for (final s in p.sections) _section(context, s),
                  const SizedBox(height: 12),
                  Text('Source changes', style: label),
                  const SizedBox(height: 4),
                  // Left to right whatever the app's direction: a right-to-left character in the
                  // source cannot reorder the lines around it.
                  Directionality(
                    textDirection: TextDirection.ltr,
                    child: DiffText.rows(
                      p.preview,
                      textKey: const ValueKey('review-diff'),
                    ),
                  ),
                ],
              ),
            ),
            // With files not shown, the screen may still make them: a diff there was no room to store is made when
            // it is asked for.
            if (rows > p.preview.length || unreadable > 0)
              Align(
                alignment: AlignmentDirectional.centerStart,
                child: TextButton(
                  onPressed: _openDiff,
                  child: Text(
                    rows > p.preview.length
                        ? 'Show all ($rows lines)'
                        : 'Show all',
                  ),
                ),
              ),
            if (unreadable > 0) Text(unreadableNote(unreadable), style: body),
            SelectionArea(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  for (final s in p.notes) _section(context, s),
                  if (p.warning case final warning?) ...[
                    const SizedBox(height: 12),
                    Text(
                      warning,
                      style: body?.copyWith(fontWeight: FontWeight.w600),
                    ),
                  ],
                ],
              ),
            ),
            if (_error case final error?) ...[
              const SizedBox(height: 8),
              Text(error, style: failed),
            ],
            const SizedBox(height: 12),
            // Wraps: "Install without seeing N files" may not fit beside Dismiss.
            Wrap(
              alignment: WrapAlignment.end,
              spacing: 8,
              runSpacing: 8,
              children: [
                // Not held back by what holds back the answers: an install runs on whatever the card does.
                if (p.canStop)
                  OutlinedButton(
                    onPressed: !armed || _stopping ? null : _stop,
                    child: const Text('Stop'),
                  )
                else
                  OutlinedButton(
                    onPressed: !armed || off ? null : () => _answer(false),
                    child: const Text('Dismiss'),
                  ),
                if (!p.blocked)
                  FilledButton(
                    onPressed: !armed || off
                        ? null
                        : () => tapInstall(
                            cut: unreadable > 0,
                            install: () => _answer(true),
                          ),
                    child: Text(accept),
                  ),
              ],
            ),
          ],
        ),
      ),
    );
  }

  /// The line a folded section shows; a tap opens and closes it.
  Widget _foldLine(String key, String summary, bool open) => Semantics(
    button: true,
    expanded: open,
    child: InkWell(
      onTap: () => setState(() => open ? _open.remove(key) : _open.add(key)),
      child: ConstrainedBox(
        constraints: const BoxConstraints(minHeight: kMinInteractiveDimension),
        child: Row(
          children: [
            Expanded(
              child: Text(
                summary,
                style: Theme.of(context).textTheme.bodyMedium,
              ),
            ),
            Icon(open ? Icons.expand_less : Icons.expand_more, size: 20),
          ],
        ),
      ),
    ),
  );

  /// A titled group of lines. Consecutive framed lines (the proposer's words) share one
  /// [AgentContentFrame].
  Widget _section(BuildContext context, UiReviewSection s) {
    final theme = Theme.of(context);
    final body = theme.textTheme.bodyMedium;
    final children = <Widget>[];
    final framed = <Widget>[];
    void flush() {
      if (framed.isEmpty) return;
      children.add(
        AgentContentFrame(
          capped: false,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [...framed],
          ),
        ),
      );
      framed.clear();
    }

    // The folded lines and, until they are opened, the button that opens them sit where the line that stands for
    // them is.
    final folds = s.folded.isNotEmpty;
    final opened = folds && _open.contains(s.key);
    for (final (index, l) in [
      for (final (i, line) in s.lines.indexed)
        if (opened && i == s.foldedAt)
          for (final f in s.folded) (i, f)
        else
          (i, line),
    ]) {
      var style = l.strong ? body?.copyWith(fontWeight: FontWeight.w600) : body;
      if (l.mono) style = style?.copyWith(fontFamily: 'monospace');
      if (l.framed) {
        framed.add(Text(l.text, style: style));
        continue;
      }
      flush();
      children.add(
        l.text.isEmpty ? const SizedBox(height: 6) : Text(l.text, style: style),
      );
      if (folds && !opened && index == s.foldedAt) {
        children.add(
          Align(
            alignment: AlignmentDirectional.centerStart,
            child: TextButton(
              onPressed: () => setState(() => _open.add(s.key)),
              child: const Text(showAllPackages),
            ),
          ),
        );
      }
    }
    flush();
    final summary = s.summary;
    final open = _open.contains(s.key);
    return Column(
      key: ValueKey('review-${s.key}'),
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const SizedBox(height: 12),
        if (s.title case final title?) ...[
          Text(
            title,
            style: theme.textTheme.labelMedium?.copyWith(
              color: theme.colorScheme.onSurfaceVariant,
            ),
          ),
          const SizedBox(height: 4),
        ],
        if (summary != null) _foldLine(s.key, summary, open),
        if (summary == null || open) ...children,
      ],
    );
  }
}
