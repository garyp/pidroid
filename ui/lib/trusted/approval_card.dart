import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import '../conversation/conversation_list_page.dart';
import '../conversation/full_text_page.dart';
import '../host.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import 'arming.dart';
import 'choice_picker.dart';
import 'keys_note.dart';
import 'trusted_frame.dart';

/// A pending approval as the trusted card (spec §7.3): every text is Rust's, from
/// `policy.db`'s pending approvals, shown as plain text and never ellipsized. Only the
/// agent's explanation (`agent_says`) and what an extension says of the permission it names
/// (`toolSays`) are not: each sits apart, under "The agent says" and "The tool says". Draw it
/// outside every agent-content box.
///
/// Top to bottom: Rust's one line (the host bold where Rust places it), the detail fields (a
/// page's URL, once), Rust's note, the extension's words, the agent's words, a picker card's items
/// ([ChoicePicker]), the scope chips (P15, only the ones Rust offers) with the selected scope's
/// line, Rust's lasting note, what the extension says each lasting scope covers, the site hint
/// on a page card, and the buttons. A page card offers its site buttons for a duration longer
/// than Once; a card whose extension has a wider scope ([UiToolSays.wider]) offers "this one"
/// and that scope, the latter for a lasting duration. The scope applies to whichever Allow is tapped; Deny is Once unless
/// the user picked a scope on this card (ruling Final I1).
///
/// Its buttons are armed ([ArmedButtons]): disabled until the card has been fully on screen
/// for [Arming.delay], and again after Rust changes what it shows. While it is on stage (its tab
/// shows, its route is current) it holds the overlay shield ([CardShield]) on [host].
class ApprovalCard extends StatefulWidget {
  const ApprovalCard({
    super.key,
    required this.approval,
    required this.onAnswer,
    required this.onPick,
    required this.onText,
    required this.host,
    this.conversationTitle,
    this.onOpenConversation,
  });

  final UiApproval approval;

  /// The title of the conversation the request belongs to, and what opens it. With
  /// [onOpenConversation] set the card starts with a row for it; while the title is still
  /// unknown the row only holds its space, so no button moves when it arrives.
  final String? conversationTitle;
  final VoidCallback? onOpenConversation;

  /// Holds the overlay shield while the card shows.
  final Host host;

  /// Answers the approval. [reach] is what an Allow covers: the request, its site (only
  /// offered when `approval.siteAllowed`), the site and its subdomains (only with
  /// `approval.domain`) or the extension's wider scope (only with `approval.toolSays.wider`,
  /// for an Allow or a Deny); any other deny gives [UiReach.page]. A `UiError` with code
  /// `already_answered` counts as success.
  final Future<void> Function(bool allow, UiScope scope, UiReach reach)
  onAnswer;

  /// Allow on a picker card (`approval.choicesTitle` set): allows the ticked items [ids] (ids
  /// of `approval.choices`, never a covered one) for [scope] (`answerPickedApproval`). Deny
  /// on a picker card is [onAnswer]. Errors as [onAnswer].
  final Future<void> Function(UiScope scope, List<String> ids) onPick;

  /// The pieces of the whole text behind a cut value (`approvalText`): [field] is
  /// `agent_says` or the field's name.
  final Future<UiEntryText> Function(String field, int offset) onText;

  /// What the card shows, as Rust sent it ([ArmedButtons.contentKey]): every field the card
  /// draws or answers by, JSON-encoded so that lists compare by value. Never a local choice
  /// (a picked scope or a tick).
  static String contentKey(UiApproval a) => jsonEncode([
    a.id,
    a.tool,
    a.what,
    a.whatTool,
    a.whatToolAt.toString(),
    a.whatHost,
    a.whatHostAt.toString(),
    [
      for (final f in a.fields) [f.name, f.value, f.cut],
    ],
    a.agentSays,
    a.agentSaysCut,
    a.note,
    a.onceAllowed,
    a.conversationAllowed,
    a.alwaysAllowed,
    a.siteAllowed,
    a.localNetwork,
    a.domain,
    a.usesKeys,
    a.keysNote,
    a.lastingNote,
    if (a.toolSays case final says?)
      [
        says.title,
        [
          for (final f in says.rows) [f.name, f.value],
        ],
        says.covers,
        says.wider?.name,
        says.wider?.covers,
      ]
    else
      null,
    a.choicesTitle,
    [
      for (final c in a.choices) [c.id, c.title, c.ticked],
    ],
    [
      for (final c in a.covered) [c.id, c.title, c.scope],
    ],
    a.maxPick.toString(),
  ]);

  @override
  State<ApprovalCard> createState() => _ApprovalCardState();
}

/// The scope chips in the design's order, with their keys (P15) and labels.
const _scopes = [
  (UiScope.once, 'scope-once', 'Once'),
  (UiScope.thisConversation, 'scope-conversation', 'This conversation'),
  (UiScope.oneHour, 'scope-1h', '1 hour'),
  (UiScope.always, 'scope-always', 'Always'),
];

/// On a picker card with a lasting scope picked: the scope is for Allow only.
const _pickerDenyOnce = 'Deny applies only to this request.';

/// The line under the chips: what the selected scope means (design "Card copy", word for
/// word). On an extension's own permission ([own]) the current conversation is "this chat", so
/// that it cannot be read as the thing asked for.
String _scopeHelp(UiScope? scope, bool own) => switch (scope) {
  null => 'Tap Always to allow this.',
  UiScope.once => 'Only for this request.',
  UiScope.thisConversation =>
    own
        ? 'When asked in this chat, until you revoke it.'
        : 'For this conversation, until you revoke it.',
  UiScope.oneHour =>
    own
        ? 'When asked in this chat, for one hour.'
        : 'For this conversation, for one hour.',
  UiScope.always => 'In every conversation, until you revoke it.',
};

class _ApprovalCardState extends State<ApprovalCard> {
  /// The duration every Allow on this card gives; null until the user picks one, on a card
  /// that offers nothing shorter than Always.
  late UiScope? _scope;

  /// The user picked a duration on this card: Deny gives [_scope] too. Until then Deny is
  /// Once, so one tap never blocks a site or capability for longer than this request (the
  /// 1-hour preselect, D1, is for Allow only).
  bool _picked = false;

  /// A picker card's ticked items (ids of `approval.choices`): Rust's preselected ones until
  /// the user changes them. Local only: it never re-arms the card.
  late Set<String> _ticked;

  /// How often the user has left the card to read a whole text: the card arms again after.
  int _reads = 0;

  /// An answer is in flight or has been given; every button stays disabled.
  bool _busy = false;
  String? _error;

  /// Rust's preselected items, at most `maxPick` (Rust caps them too).
  static Set<String> _defaultTicks(UiApproval a) =>
      ChoicePicker.defaultTicks(a.choices, a.maxPick.toInt());

  /// A page card: "Allow page" and "Allow site" (Rust's `siteAllowed`, never on a
  /// local-network hop).
  static bool _page(UiApproval a) => a.siteAllowed && !a.localNetwork;

  /// The fields a card whose line has a bold part shows without a label: what they are reads
  /// from the value (a net card's method and URL, a folder card's operation).
  static const _bare = {'method', 'url', 'operation'};

  /// Whether the card shows [scope]'s chip, as Rust says. Every card but a local-network one
  /// shows Always: where Rust does not allow it (`alwaysAllowed`), it is for Deny alone.
  static bool _offers(UiApproval a, UiScope scope) => switch (scope) {
    UiScope.once => a.onceAllowed || a.localNetwork,
    UiScope.thisConversation || UiScope.oneHour => a.conversationAllowed,
    UiScope.always => !a.localNetwork,
  };

  /// A local-network hop (Rust's `localNetwork`) is allowed once or denied: Rust refuses any
  /// other answer. A page card starts at 1 hour (owner, D1); any other card at Once when it
  /// takes Once, else at the shortest duration it offers. Always is never preselected.
  static UiScope? _defaultScope(UiApproval a) {
    if (a.localNetwork) return UiScope.once;
    if (_page(a) && a.conversationAllowed) return UiScope.oneHour;
    return _scopes
        .map((s) => s.$1)
        .where((s) => s != UiScope.always && _offers(a, s))
        .firstOrNull;
  }

  @override
  void initState() {
    super.initState();
    _scope = _defaultScope(widget.approval);
    _ticked = _defaultTicks(widget.approval);
  }

  @override
  void didUpdateWidget(ApprovalCard old) {
    super.didUpdateWidget(old);
    if (old.approval.id != widget.approval.id) {
      _scope = _defaultScope(widget.approval);
      _ticked = _defaultTicks(widget.approval);
      _picked = false;
      _busy = false;
      _error = null;
    } else if (_scope == null || !_offers(widget.approval, _scope!)) {
      _scope = _defaultScope(widget.approval);
    }
    // Rust changed the picker's items (same card): start again from its preselection.
    if (old.approval.id == widget.approval.id &&
        _pickerKey(old.approval) != _pickerKey(widget.approval)) {
      _ticked = _defaultTicks(widget.approval);
    }
  }

  /// What the picker shows: when Rust changes it, the picker starts afresh.
  static String _pickerKey(UiApproval a) => jsonEncode([
    a.choicesTitle,
    [
      for (final c in a.choices) [c.id, c.title, c.ticked],
    ],
    [
      for (final c in a.covered) [c.id, c.title, c.scope],
    ],
    a.maxPick.toString(),
  ]);

  /// Deny is Once unless the user picked a scope (Final I1); on a picker card always Once
  /// (preflight H20: a lasting deny at the source's root would also cut the covered items).
  /// Opens the whole text behind [field]'s cut view. Reading answers nothing, so it needs no
  /// arming; the buttons arm again on the way back.
  void _showAll(String field) {
    setState(() => _reads++);
    Navigator.of(context).push(
      MaterialPageRoute<void>(
        // Left to right, as the card shows it.
        builder: (_) => Directionality(
          textDirection: TextDirection.ltr,
          child: FullTextPage(read: (offset) => widget.onText(field, offset)),
        ),
      ),
    );
  }

  Widget _showAllButton(String field) => Align(
    alignment: AlignmentDirectional.centerStart,
    child: TextButton(
      key: ValueKey('show-all-$field'),
      onPressed: () => _showAll(field),
      child: const Text('Show all'),
    ),
  );

  Future<void> _answer(bool allow, [UiReach reach = UiReach.page]) => _send(() {
    final scope = allow || _denyTakesScope ? _scope! : UiScope.once;
    return widget.onAnswer(allow, scope, reach);
  });

  bool get _denyTakesScope => _picked && widget.approval.choicesTitle == null;

  /// Allow on a picker card: the ticked items, in Rust's order.
  Future<void> _pick() => _send(
    () => widget.onPick(_scope!, [
      for (final c in widget.approval.choices)
        if (_ticked.contains(c.id)) c.id,
    ]),
  );

  Future<void> _send(Future<void> Function() send) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await send();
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
    return ArmedButtons(
      shieldHost: widget.host,
      contentKey: (ApprovalCard.contentKey(a), _reads),
      armsAtEnd: true,
      builder: (context, armed, tall) => _card(context, a, page, armed, tall),
    );
  }

  Widget _card(
    BuildContext context,
    UiApproval a,
    bool page,
    bool armed,
    bool tall,
  ) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final label = theme.textTheme.labelMedium?.copyWith(
      color: scheme.onSurfaceVariant,
    );
    final body = theme.textTheme.bodyMedium;
    final line = theme.textTheme.bodyLarge;
    final quoted = body?.copyWith(fontStyle: FontStyle.italic);
    // A card with a bold part (Rust's `whatHost`: a host or a folder) shows its [_bare] fields
    // unlabelled; a device action's fields keep their labels.
    final unlabelled = a.whatHost != null;
    // Always picked where Rust allows no such grant: the card offers Deny alone.
    final denyOnly = _scope == UiScope.always && !a.alwaysAllowed;
    // What an Allow would give lasts beyond this request.
    final lasting = _scope != null && _scope != UiScope.once && !denyOnly;
    // A site is never allowed for one request.
    final sites = page && lasting;
    // The extension's wider scope: nothing wider covers one request, and Deny takes it only
    // while Deny itself lasts.
    final wider = a.toolSays?.wider;
    final allowWider = wider != null && lasting;
    final denyWider =
        wider != null && _denyTakesScope && _scope != UiScope.once;
    // Disabled until armed, and while an answer is in flight.
    final open = armed && !_busy;
    final allow = open && _scope != null;
    return TrustedFrame(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (widget.onOpenConversation case final openConversation?)
            Visibility(
              visible: widget.conversationTitle != null,
              maintainSize: true,
              maintainAnimation: true,
              maintainState: true,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  _ConversationRow(
                    title: widget.conversationTitle ?? '',
                    onTap: openConversation,
                  ),
                  const Divider(),
                ],
              ),
            ),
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
                  if (!unlabelled || !_bare.contains(f.name))
                    Text(f.name, style: label),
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
                  if (f.cut) _showAllButton(f.name),
                ],
                // Rust's own lines about the request, never folded.
                for (final line in a.note) ...[
                  const SizedBox(height: 8),
                  Directionality(
                    textDirection: TextDirection.ltr,
                    child: Text(line, style: body),
                  ),
                ],
                // Rust's line naming the saved keys this approval also lets requests use
                // (C22): never worded here.
                if (a.keysNote case final note?) ...[
                  const SizedBox(height: 8),
                  KeysNote(note),
                ],
                if (a.toolSays case final says?) ...[
                  const SizedBox(height: 12),
                  Text('The tool says', style: label),
                  const SizedBox(height: 4),
                  // Clipped: stacked combining marks can paint past a line's box, over
                  // the card's own words.
                  ClipRect(
                    child: _Quoted(
                      key: const ValueKey('tool-says'),
                      children: [
                        Text(says.title, style: quoted),
                        for (final f in says.rows) ...[
                          const SizedBox(height: 8),
                          Text(f.name, style: label),
                          SelectableText(f.value, style: quoted),
                        ],
                      ],
                    ),
                  ),
                ],
                if (a.agentSays case final says?) ...[
                  const SizedBox(height: 12),
                  Text('The agent says', style: label),
                  const SizedBox(height: 4),
                  _Quoted(
                    key: const ValueKey('agent-says'),
                    children: [Text(says, style: quoted)],
                  ),
                  if (a.agentSaysCut) _showAllButton('agent_says'),
                ],
              ],
            ),
          ),
          if (a.choicesTitle case final title?) ...[
            const SizedBox(height: 12),
            ChoicePicker(
              // A new card, or new items from Rust: the picker starts afresh, as [_ticked].
              key: ValueKey((a.id, _pickerKey(a))),
              title: title,
              choices: a.choices,
              covered: a.covered,
              maxPick: a.maxPick.toInt(),
              enabled: open,
              onChanged: (ids) => setState(() => _ticked = ids),
            ),
          ],
          if (!a.localNetwork) ...[
            const SizedBox(height: 16),
            // One small choice, for whichever Allow is tapped (owner), and for Deny once
            // picked. Chips wrap on a narrow phone (P15).
            Wrap(
              key: const ValueKey('scopes'),
              alignment: WrapAlignment.end,
              spacing: 8,
              runSpacing: 4,
              children: [
                for (final (scope, key, text) in _scopes)
                  if (_offers(a, scope))
                    ChoiceChip(
                      key: ValueKey(key),
                      label: Text(
                        a.toolSays != null && scope == UiScope.thisConversation
                            ? 'In this chat'
                            : text,
                      ),
                      visualDensity: VisualDensity.compact,
                      showCheckmark: false,
                      selected: _scope == scope,
                      onSelected: !open
                          ? null
                          : (_) => setState(() {
                              _scope = scope;
                              _picked = true;
                            }),
                    ),
              ],
            ),
            const SizedBox(height: 4),
            Text(
              denyOnly
                  ? 'Only to deny, until you revoke it.'
                  : _scopeHelp(_scope, a.toolSays != null),
              key: const ValueKey('scope-help'),
              textAlign: TextAlign.end,
              style: label,
            ),
            // On a picker card the scope is Allow's only: Deny is always Once (H20).
            if (a.choicesTitle != null && lasting)
              Text(
                _pickerDenyOnce,
                key: const ValueKey('picker-deny-once'),
                textAlign: TextAlign.end,
                style: label,
              ),
            // Rust's note for a lasting grant that reaches further than the card's line.
            if (a.lastingNote case final note? when lasting)
              Text(
                note,
                key: const ValueKey('lasting-note'),
                textAlign: TextAlign.end,
                style: label,
              ),
            // What the extension says each lasting scope covers, clipped as its words above.
            if (a.toolSays?.covers case final covers?
                when lasting || denyWider) ...[
              const SizedBox(height: 8),
              Text('The tool says', style: label),
              const SizedBox(height: 4),
              ClipRect(
                child: _Quoted(
                  key: const ValueKey('tool-covers'),
                  children: [Text(covers, style: quoted)],
                ),
              ),
            ],
            if (wider != null && (allowWider || denyWider)) ...[
              const SizedBox(height: 8),
              Text('For all, the tool says', style: label),
              const SizedBox(height: 4),
              ClipRect(
                child: _Quoted(
                  key: const ValueKey('tool-covers-all'),
                  children: [Text(wider.covers, style: quoted)],
                ),
              ),
            ],
            if ((lasting || denyWider) &&
                (a.toolSays?.covers != null || wider != null))
              const SizedBox(height: 8),
          ],
          if (_error case final error?) ...[
            const SizedBox(height: 8),
            Text(error, style: body?.copyWith(color: scheme.error)),
          ],
          if (sites) ...[
            const SizedBox(height: 12),
            // A site grant is `net:<origin>` for any target, every page and every method; a
            // subdomain grant the same for every host under Rust's registrable domain.
            Text(
              'Site options allow any request, not just this page.'
              '${a.domain == null ? '' : ' "And subdomains" covers all of ${a.domain}.'}',
              style: label,
            ),
          ],
          // On a tall card the ticked items may be above the screen, and Allow grants them.
          if (tall && a.choicesTitle != null) ...[
            const SizedBox(height: 12),
            Text('Items selected: ${_ticked.length}', style: body),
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
                child: Text(denyWider ? 'Deny this one' : 'Deny'),
              ),
              if (denyWider)
                OutlinedButton(
                  onPressed: open ? () => _answer(false, UiReach.wider) : null,
                  // Clipped: the name is the extension's, as the covers boxes are.
                  child: ClipRect(child: Text('Deny ${wider.name}')),
                ),
              if (denyOnly)
                ...[]
              else if (a.localNetwork)
                FilledButton(
                  onPressed: allow ? () => _answer(true) : null,
                  child: const Text('Allow once'),
                )
              else if (page) ...[
                FilledButton(
                  onPressed: allow ? () => _answer(true) : null,
                  child: const Text('Allow page'),
                ),
                if (sites)
                  FilledButton.tonal(
                    onPressed: allow ? () => _answer(true, UiReach.site) : null,
                    child: const Text('Allow site'),
                  ),
                if (sites && a.domain != null)
                  FilledButton.tonal(
                    onPressed: allow
                        ? () => _answer(true, UiReach.siteAndSubdomains)
                        : null,
                    child: const Text('Allow site and subdomains'),
                  ),
              ] else if (wider != null) ...[
                FilledButton(
                  onPressed: allow ? () => _answer(true) : null,
                  child: const Text('Allow this one'),
                ),
                if (allowWider)
                  FilledButton.tonal(
                    onPressed: allow
                        ? () => _answer(true, UiReach.wider)
                        : null,
                    child: ClipRect(child: Text('Allow ${wider.name}')),
                  ),
              ] else if (a.choicesTitle != null)
                // A picker card allows only with at least one new tick.
                FilledButton(
                  onPressed: allow && _ticked.isNotEmpty ? _pick : null,
                  child: const Text('Allow'),
                )
              else
                FilledButton(
                  onPressed: allow ? () => _answer(true) : null,
                  child: const Text('Allow'),
                ),
            ],
          ),
        ],
      ),
    );
  }
}

/// Words that are not Rust's (the agent's, an extension's): a quote-style inset, apart from
/// the card's own text, shown as plain text left to right so a right-to-left character cannot
/// reorder them.
class _Quoted extends StatelessWidget {
  const _Quoted({super.key, required this.children});

  final List<Widget> children;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return DecoratedBox(
      decoration: BoxDecoration(
        color: scheme.surfaceContainerHighest,
        border: BorderDirectional(
          start: BorderSide(color: scheme.outline, width: 3),
        ),
      ),
      child: Padding(
        padding: const EdgeInsets.fromLTRB(12, 8, 8, 8),
        child: Directionality(
          textDirection: TextDirection.ltr,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: children,
          ),
        ),
      ),
    );
  }
}

/// The conversation a card's request belongs to. The title is untrusted text the agent can
/// influence, so it shows under Rust's label and in the agent content frame, apart from the
/// card's own words. The row opens the conversation whether or not the card is armed, since it
/// answers nothing.
class _ConversationRow extends StatelessWidget {
  const _ConversationRow({required this.title, required this.onTap});

  final String title;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) => Semantics(
    button: true,
    child: InkWell(
      key: const ValueKey('approval-conversation'),
      onTap: onTap,
      child: ConstrainedBox(
        constraints: const BoxConstraints(minHeight: kMinInteractiveDimension),
        child: Row(
          children: [
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Text(
                    'From conversation',
                    style: Theme.of(context).textTheme.labelSmall,
                  ),
                  const SizedBox(height: 4),
                  // Left to right, so a right-to-left title cannot reorder the row.
                  Directionality(
                    textDirection: TextDirection.ltr,
                    child: ConversationTitle(title),
                  ),
                ],
              ),
            ),
            const SizedBox(width: 8),
            const Icon(Icons.arrow_forward, size: 18),
          ],
        ),
      ),
    ),
  );
}
