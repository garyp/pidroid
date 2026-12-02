// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import 'trusted_frame.dart';

/// A pending approval as the trusted card (spec §7.3): every text is Rust's, from
/// `policy.db`'s pending approvals, shown as plain text and never ellipsized. Only the
/// agent's explanation (`agent_says`) is the agent's, and it sits apart under
/// "The agent says". Draw it outside every agent-content box.
class ApprovalCard extends StatefulWidget {
  const ApprovalCard({
    super.key,
    required this.approval,
    required this.onAnswer,
  });

  final UiApproval approval;

  /// Answers the approval; [site] is "Allow this site" (only offered when
  /// `approval.siteAllowed`). A `UiError` with code `already_answered` counts as success.
  final Future<void> Function(bool allow, UiScope scope, bool site) onAnswer;

  @override
  State<ApprovalCard> createState() => _ApprovalCardState();
}

class _ApprovalCardState extends State<ApprovalCard> {
  late UiScope _scope;

  /// The user picked [_scope] on this card. Until then "Allow this site" answers 1 hour
  /// (owner, 2026-12-02), whatever the page default.
  bool _scopePicked = false;

  UiScope get _siteScope => _scopePicked ? _scope : UiScope.oneHour;

  /// An answer is in flight or has been given; both buttons stay disabled.
  bool _busy = false;
  String? _error;

  /// The request's origin (Rust's `origin` field), or its capability when there is none.
  static String _origin(UiApproval a) =>
      a.fields.where((f) => f.name == 'origin').firstOrNull?.value ??
      a.capability;

  static String _duration(UiScope s) => switch (s) {
    UiScope.once => 'for this call only',
    UiScope.oneHour => 'for 1 hour',
    UiScope.always => 'until you revoke it',
  };

  // A local-network hop (Rust's `localNetwork`) is allowed once or denied: Rust refuses any
  // other answer.
  static UiScope _defaultScope(UiApproval a) =>
      a.onceAllowed || a.localNetwork ? UiScope.once : UiScope.oneHour;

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
      _scopePicked = false;
      _busy = false;
      _error = null;
    } else if (!widget.approval.onceAllowed && _scope == UiScope.once) {
      _scope = UiScope.oneHour;
    }
  }

  Future<void> _answer(bool allow, {bool site = false}) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await widget.onAnswer(allow, site ? _siteScope : _scope, site);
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

  @override
  Widget build(BuildContext context) {
    final a = widget.approval;
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final label = theme.textTheme.labelMedium?.copyWith(
      color: scheme.onSurfaceVariant,
    );
    final body = theme.textTheme.bodyMedium;
    return TrustedFrame(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          // Every text is selectable: the field values on their own, the rest through here.
          SelectionArea(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Text('Tool: ${a.tool}', style: body),
                const SizedBox(height: 4),
                Text(
                  a.capability,
                  style: body?.copyWith(fontFamily: 'monospace'),
                ),
                for (final f in a.fields) ...[
                  const SizedBox(height: 8),
                  Text(f.name, style: label),
                  // Isolated left to right: a right-to-left character in a value cannot
                  // reorder the card's text around it.
                  Directionality(
                    textDirection: TextDirection.ltr,
                    child: SelectableText(
                      f.value,
                      // Bold against look-alike hosts: `net`'s origin, a link's origin (G2).
                      style: f.name == 'origin'
                          ? body?.copyWith(fontWeight: FontWeight.bold)
                          : body,
                    ),
                  ),
                ],
                const SizedBox(height: 12),
                Text(a.description, style: body),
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
          const SizedBox(height: 16),
          if (!a.localNetwork)
            SegmentedButton<UiScope>(
              segments: [
                if (a.onceAllowed)
                  const ButtonSegment(value: UiScope.once, label: Text('Once')),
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
              onSelectionChanged: _busy
                  ? null
                  : (s) => setState(() {
                      _scope = s.single;
                      _scopePicked = true;
                    }),
            ),
          if (_error case final error?) ...[
            const SizedBox(height: 8),
            Text(error, style: body?.copyWith(color: scheme.error)),
          ],
          if (a.siteAllowed && !a.localNetwork) ...[
            const SizedBox(height: 12),
            // A site grant is `net:<origin>` for any target: every page and every method,
            // for the duration "Allow this site" answers.
            Text(
              '"Allow this site" covers any request to ${_origin(a)} '
              '${_duration(_siteScope)}, not just this page.',
              style: label,
            ),
          ],
          const SizedBox(height: 12),
          // Wraps on a narrow screen: three buttons do not fit 320 dp in a row.
          Wrap(
            alignment: WrapAlignment.end,
            spacing: 8,
            runSpacing: 8,
            children: [
              OutlinedButton(
                onPressed: _busy ? null : () => _answer(false),
                child: const Text('Deny'),
              ),
              if (a.localNetwork)
                FilledButton(
                  onPressed: _busy ? null : () => _answer(true),
                  child: const Text('Allow once'),
                )
              else if (a.siteAllowed) ...[
                FilledButton(
                  onPressed: _busy ? null : () => _answer(true),
                  child: const Text('Allow this page'),
                ),
                FilledButton.tonal(
                  onPressed: _busy ? null : () => _answer(true, site: true),
                  child: const Text('Allow this site'),
                ),
              ] else
                FilledButton(
                  onPressed: _busy ? null : () => _answer(true),
                  child: const Text('Allow'),
                ),
            ],
          ),
        ],
      ),
    );
  }
}
