import 'dart:convert';

// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../host.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import 'arming.dart';
import 'keys_note.dart';
import 'trusted_frame.dart';

/// A pending approval as the trusted card (spec §7.3): every text is Rust's, from
/// `policy.db`'s pending approvals, shown as plain text and never ellipsized. Only the
/// agent's explanation (`agent_says`) is the agent's, and it sits apart under
/// "The agent says". Draw it outside every agent-content box.
///
/// Top to bottom: Rust's one line (the host bold where Rust places it), the detail fields (a
/// page's URL, once), the agent's words, one small duration choice, the site hint on a page
/// card, and the buttons. The duration applies to whichever Allow is tapped; Deny is Once
/// unless the user picked a duration on this card (ruling Final I1).
///
/// Its buttons are armed ([ArmedButtons]): disabled until the card has been fully on screen
/// for [Arming.delay], and again after Rust changes what it shows. While it is on stage (its tab
/// shows, its route is current) it holds the overlay shield ([CardShield]) on [host].
class ApprovalCard extends StatefulWidget {
  const ApprovalCard({
    super.key,
    required this.approval,
    required this.onAnswer,
    required this.host,
  });

  final UiApproval approval;

  /// Holds the overlay shield while the card shows.
  final Host host;

  /// Answers the approval. [reach] is what an Allow covers: the request, its site (only
  /// offered when `approval.siteAllowed`) or the site and its subdomains (only with
  /// `approval.domain`); a deny gives [UiReach.page]. A `UiError` with code
  /// `already_answered` counts as success.
  final Future<void> Function(bool allow, UiScope scope, UiReach reach)
  onAnswer;

  @override
  State<ApprovalCard> createState() => _ApprovalCardState();
}

class _ApprovalCardState extends State<ApprovalCard> {
  /// The duration every Allow on this card gives.
  late UiScope _scope;

  /// The user picked a duration on this card: Deny gives [_scope] too. Until then Deny is
  /// Once, so one tap never blocks a site or capability for longer than this request (the
  /// 1-hour preselect, D1, is for Allow only).
  bool _picked = false;

  /// An answer is in flight or has been given; every button stays disabled.
  bool _busy = false;
  String? _error;

  /// A page card: "Allow page" and "Allow site" (Rust's `siteAllowed`, never on a
  /// local-network hop).
  static bool _page(UiApproval a) => a.siteAllowed && !a.localNetwork;

  /// A local-network hop (Rust's `localNetwork`) is allowed once or denied: Rust refuses any
  /// other answer. A page card starts at 1 hour (owner, D1); any other card at Once when it
  /// takes Once.
  static UiScope _defaultScope(UiApproval a) {
    if (a.localNetwork) return UiScope.once;
    if (_page(a)) return UiScope.oneHour;
    return a.onceAllowed ? UiScope.once : UiScope.oneHour;
  }

  /// What the card shows, as Rust sent it ([ArmedButtons.contentKey]): every field the card
  /// draws or answers by, JSON-encoded so that lists compare by value. Never a local choice.
  static String contentKey(UiApproval a) => jsonEncode([
    a.id,
    a.tool,
    a.what,
    a.whatTool,
    a.whatToolAt.toString(),
    a.whatHost,
    a.whatHostAt.toString(),
    [
      for (final f in a.fields) [f.name, f.value],
    ],
    a.agentSays,
    a.onceAllowed,
    a.conversationAllowed,
    a.siteAllowed,
    a.localNetwork,
    a.domain,
    a.siteLabel,
    a.domainLabel,
    a.usesKeys,
    a.keysNote,
  ]);

  @override
  void initState() {
    super.initState();
    _scope = _defaultScope(widget.approval);
  }

  @override
  void didUpdateWidget(ApprovalCard old) {
    super.didUpdateWidget(old);
    if (old.approval.id != widget.approval.id) {
      _scope = _defaultScope(widget.approval);
      _picked = false;
      _busy = false;
      _error = null;
    } else if (!widget.approval.onceAllowed &&
        !widget.approval.localNetwork &&
        _scope == UiScope.once) {
      _scope = UiScope.oneHour;
    } else if (!widget.approval.conversationAllowed &&
        _scope == UiScope.thisConversation) {
      _scope = _defaultScope(widget.approval);
    }
  }

  Future<void> _answer(bool allow, [UiReach reach = UiReach.page]) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final scope = allow || _picked ? _scope : UiScope.once;
      await widget.onAnswer(allow, scope, reach);
      // Answered: the card leaves when the approval leaves the pending list.
    } on UiError catch (e) {
      if (e.code == 'already_answered' || !mounted) return;
      setState(() {
        _busy = false;
        _error = e.message;
      });
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _busy = false;
        _error = '$e';
      });
    }
  }

  /// Rust's line: the tool's name set apart as code and the host bold, each where Rust
  /// places it (never searched for: a tool named like the host stays code, the host bold). A
  /// place that does not hold its text is ignored, and that part shows plain.
  static TextSpan _what(UiApproval a, TextStyle? body, ColorScheme scheme) {
    final what = a.what;
    final parts = <(int, String, TextStyle?)>[];
    void place(String? text, int at, TextStyle? style) {
      if (text == null ||
          text.isEmpty ||
          at < 0 ||
          at > what.length ||
          !what.startsWith(text, at)) {
        return;
      }
      parts.add((at, text, style));
    }

    // The tool's name is the caller's: code, so it never reads as Rust's words.
    place(
      a.whatTool,
      a.whatToolAt.toInt(),
      body?.copyWith(
        fontFamily: 'monospace',
        backgroundColor: scheme.surfaceContainerHighest,
      ),
    );
    place(
      a.whatHost,
      a.whatHostAt.toInt(),
      body?.copyWith(fontWeight: FontWeight.bold),
    );
    parts.sort((x, y) => x.$1.compareTo(y.$1));
    final spans = <TextSpan>[];
    var end = 0;
    for (final (at, text, style) in parts) {
      if (at < end) continue; // Overlapping places: the first wins.
      if (at > end) spans.add(TextSpan(text: what.substring(end, at)));
      spans.add(TextSpan(text: text, style: style));
      end = at + text.length;
    }
    if (spans.isEmpty) return TextSpan(text: what);
    if (end < what.length) spans.add(TextSpan(text: what.substring(end)));
    return TextSpan(children: spans);
  }

  @override
  Widget build(BuildContext context) {
    final a = widget.approval;
    final page = _page(a);
    // Rust's text for the site buttons while Once is picked: the hour they grant then.
    final once = _scope == UiScope.once;
    final siteLabel = (once ? a.siteLabel : null) ?? 'Allow site';
    final domainLabel =
        (once ? a.domainLabel : null) ?? 'Allow site and subdomains';
    return ArmedButtons(
      shieldHost: widget.host,
      contentKey: contentKey(a),
      builder: (context, armed) =>
          _card(context, a, page, armed, siteLabel, domainLabel),
    );
  }

  Widget _card(
    BuildContext context,
    UiApproval a,
    bool page,
    bool armed,
    String siteLabel,
    String domainLabel,
  ) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final label = theme.textTheme.labelMedium?.copyWith(
      color: scheme.onSurfaceVariant,
    );
    final body = theme.textTheme.bodyMedium;
    final line = theme.textTheme.bodyLarge;
    // A `net` card (Rust names its host) shows its URL alone; a device action's fields keep
    // their labels.
    final unlabelled = a.whatHost != null;
    // Disabled until armed, and while an answer is in flight.
    final open = armed && !_busy;
    return TrustedFrame(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          // Every text is selectable: the field values on their own, the rest through here.
          SelectionArea(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                // Isolated left to right, like every Rust value: a right-to-left character
                // cannot reorder the line around the host.
                Directionality(
                  textDirection: TextDirection.ltr,
                  child: Text.rich(_what(a, line, scheme), style: line),
                ),
                for (final f in a.fields) ...[
                  const SizedBox(height: 8),
                  if (!unlabelled) Text(f.name, style: label),
                  Directionality(
                    textDirection: TextDirection.ltr,
                    child: SelectableText(
                      f.value,
                      // A page's URL in monospace; a link's origin bold against look-alike
                      // hosts (G2).
                      style: unlabelled
                          ? body?.copyWith(fontFamily: 'monospace')
                          : f.name == 'origin'
                          ? body?.copyWith(fontWeight: FontWeight.bold)
                          : body,
                    ),
                  ),
                ],
                // Rust's line naming the saved keys this approval also lets requests use
                // (C22): never worded here.
                if (a.keysNote case final note?) ...[
                  const SizedBox(height: 8),
                  KeysNote(note),
                ],
                if (a.agentSays case final says?) ...[
                  const SizedBox(height: 12),
                  Text('The agent says', style: label),
                  const SizedBox(height: 4),
                  // The agent's own words: a quote-style italic inset, apart from Rust's text
                  // above (still plain text).
                  DecoratedBox(
                    key: const ValueKey('agent-says'),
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
              ],
            ),
          ),
          if (!a.localNetwork) ...[
            const SizedBox(height: 16),
            // One small choice, for whichever Allow is tapped (owner), and for Deny once
            // picked.
            Align(
              alignment: AlignmentDirectional.centerEnd,
              child: SegmentedButton<UiScope>(
                style: const ButtonStyle(visualDensity: VisualDensity.compact),
                segments: [
                  if (a.onceAllowed)
                    const ButtonSegment(
                      value: UiScope.once,
                      label: Text('Once'),
                    ),
                  // Rust's `conversationAllowed`: the call belongs to a conversation's
                  // thread and the card takes a lasting scope (Phase 6a; Task 10 lays the
                  // four scopes out as chips).
                  if (a.conversationAllowed)
                    const ButtonSegment(
                      value: UiScope.thisConversation,
                      label: Text('This conversation'),
                    ),
                  const ButtonSegment(
                    value: UiScope.oneHour,
                    label: Text('1 hour'),
                  ),
                  const ButtonSegment(
                    value: UiScope.always,
                    label: Text('Always'),
                  ),
                ],
                selected: {_scope},
                showSelectedIcon: false,
                onSelectionChanged: !open
                    ? null
                    : (s) => setState(() {
                        _scope = s.single;
                        _picked = true;
                      }),
              ),
            ),
          ],
          if (_error case final error?) ...[
            const SizedBox(height: 8),
            Text(error, style: body?.copyWith(color: scheme.error)),
          ],
          if (page) ...[
            const SizedBox(height: 12),
            // A site grant is `net:<origin>` for any target, every page and every method; a
            // subdomain grant the same for every host under Rust's registrable domain.
            Text(
              'Site options allow any request, not just this page.'
              '${a.domain == null ? '' : ' "And subdomains" covers all of ${a.domain}.'}',
              style: label,
            ),
          ],
          const SizedBox(height: 12),
          // Wraps on a narrow screen: four buttons do not fit 320 dp in a row.
          Wrap(
            alignment: WrapAlignment.end,
            spacing: 8,
            runSpacing: 8,
            children: [
              OutlinedButton(
                onPressed: open ? () => _answer(false) : null,
                child: const Text('Deny'),
              ),
              if (a.localNetwork)
                FilledButton(
                  onPressed: open ? () => _answer(true) : null,
                  child: const Text('Allow once'),
                )
              else if (page) ...[
                FilledButton(
                  onPressed: open ? () => _answer(true) : null,
                  child: const Text('Allow page'),
                ),
                FilledButton.tonal(
                  onPressed: open ? () => _answer(true, UiReach.site) : null,
                  child: Text(siteLabel),
                ),
                if (a.domain != null)
                  FilledButton.tonal(
                    onPressed: open
                        ? () => _answer(true, UiReach.siteAndSubdomains)
                        : null,
                    child: Text(domainLabel),
                  ),
              ] else
                FilledButton(
                  onPressed: open ? () => _answer(true) : null,
                  child: const Text('Allow'),
                ),
            ],
          ),
        ],
      ),
    );
  }
}
