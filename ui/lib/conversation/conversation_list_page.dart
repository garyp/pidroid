import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../agent_frame.dart';
import '../gateway/gateway.dart';
import '../relative_time.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import 'conversation_search.dart';

/// [rows] as every list of conversations shows them: pinned first, then Rust's order (the most
/// recently updated first).
List<UiConversationMeta> orderedConversations(List<UiConversationMeta> rows) =>
    [
      for (final pinned in [true, false])
        for (final r in rows)
          if (r.pinned == pinned) r,
    ];

/// What [ConversationListPage] pops with: the conversation to show, or a new one (`id` null),
/// and the message to show it at, for one found by its text (`entryId`).
typedef ConversationChoice = ({String? id, String? entryId});

/// Every conversation, full screen, with whole titles and a search: the conversations whose
/// title matches, at once, then under **In messages** those that match in their text only
/// ([ConversationSearch]), each group in the list's order, each with its newest matching
/// message and, for more than one, a line that opens to the others ([otherMatchRows]). A title
/// match with matching messages has that line too, counting them all.
///
/// Archived conversations are left out: the **Archived (n)** chip, there while there are any,
/// lists them in place of the others. A search covers them all and ignores the chip, those
/// archived last under **Archived**.
///
/// A tap on a row or **New conversation** pops the page with a
/// [ConversationChoice]; Back pops it with nothing, returning to where the user was. A long
/// press offers [conversationActions].
class ConversationListPage extends StatefulWidget {
  const ConversationListPage({
    super.key,
    required this.gateway,
    required this.conversations,
    required this.shownId,
  });

  final Gateway gateway;

  /// The conversation list, current while the page is open.
  final ValueListenable<List<UiConversationMeta>> conversations;

  /// The conversation Rust shows: its row is `selected`.
  final String? shownId;

  @override
  State<ConversationListPage> createState() => _ConversationListPageState();
}

class _ConversationListPageState extends State<ConversationListPage> {
  String _query = '';

  /// The chip is selected: the archived conversations are listed.
  bool _archived = false;
  late final _search = ConversationSearch(widget.gateway);

  @override
  void dispose() {
    _search.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Chats')),
      floatingActionButton: FloatingActionButton.extended(
        onPressed: () => Navigator.pop<ConversationChoice>(context, (
          id: null,
          entryId: null,
        )),
        icon: const Icon(Icons.add),
        label: const Text('New conversation'),
      ),
      body: SafeArea(
        child: Column(
          children: [
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 8, 16, 8),
              child: SearchBar(
                hintText: 'Search conversations',
                leading: const Icon(Icons.search),
                elevation: const WidgetStatePropertyAll(0),
                onChanged: (q) {
                  setState(() => _query = q);
                  _search.query(q);
                },
              ),
            ),
            Expanded(
              child: ListenableBuilder(
                listenable: Listenable.merge([widget.conversations, _search]),
                builder: (context, _) => _results(context),
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _results(BuildContext context) {
    final words = searchWords(_query);
    final hits = {
      for (final h in _search.found?.hits ?? <UiConversationHit>[]) h.id: h,
    };
    final rows = orderedConversations(widget.conversations.value);
    final archivedCount = rows.where((r) => r.archived).length;
    // With none left the chip goes, and is not selected when it comes back.
    if (archivedCount == 0) _archived = false;
    final searching = words.isNotEmpty;
    final titled = <UiConversationMeta>[];
    final inText = <UiConversationMeta>[];
    final archived = <UiConversationMeta>[];
    final archivedInText = <UiConversationMeta>[];
    for (final r in rows) {
      if (!searching && r.archived != _archived) continue;
      // Only a search lists archived conversations apart from the others.
      final apart = searching && r.archived;
      if (titleMatches(r.title, words)) {
        (apart ? archived : titled).add(r);
      } else if (hits[r.id]?.excerpt.isNotEmpty ?? false) {
        (apart ? archivedInText : inText).add(r);
      }
    }
    archived.addAll(archivedInText);
    final now = DateTime.now();
    void open(String id, String? entryId) =>
        Navigator.pop<ConversationChoice>(context, (id: id, entryId: entryId));
    Widget tile(UiConversationMeta r, [UiConversationHit? hit]) =>
        ConversationTile(
          key: ValueKey(r.id),
          row: r,
          selected: r.id == widget.shownId,
          now: now,
          fullTitle: true,
          excerpt: hit == null
              ? null
              : SearchExcerpt(who: hit.who, excerpt: hit.excerpt, words: words),
          padding: const EdgeInsets.symmetric(horizontal: 16),
          onTap: () => open(r.id, hit?.entryId),
          onLongPress: () => conversationActions(context, widget.gateway, r),
        );
    // A row found by its title shows no excerpt: its matches are all under its line.
    List<Widget> found(UiConversationMeta r) {
      final hit = hits[r.id];
      final byTitle = titleMatches(r.title, words);
      return [
        tile(r, byTitle ? null : hit),
        if (hit != null)
          ...otherMatchRows(
            _search,
            hit,
            words: words,
            titled: byTitle,
            onTap: (entryId) => open(r.id, entryId),
          ),
      ];
    }

    final theme = Theme.of(context);
    Widget heading(String text) => Padding(
      padding: const EdgeInsets.fromLTRB(16, 12, 16, 4),
      child: Text(text, style: theme.textTheme.titleSmall),
    );
    Widget line(String text) => Padding(
      padding: const EdgeInsets.fromLTRB(16, 16, 16, 8),
      child: Text(text, textAlign: TextAlign.center),
    );
    final state = _search.state;
    final none = titled.isEmpty && inText.isEmpty && archived.isEmpty;
    final items = <Widget>[
      if (inText.isNotEmpty && titled.isNotEmpty) heading('In titles'),
      for (final r in titled) ...found(r),
      if (inText.isNotEmpty) heading('In messages'),
      for (final r in inText) ...found(r),
      if (archived.isNotEmpty) heading('Archived'),
      for (final r in archived) ...found(r),
      if (state == TextSearch.searching) line('Searching messages…'),
      if (state == TextSearch.failed) line("Couldn't search message text."),
      if (_search.found?.partial ?? false)
        line('Only part of your history was searched.'),
      if (searching &&
          none &&
          (state == TextSearch.off || state == TextSearch.done))
        line('No conversations match.'),
    ];
    final list = !searching && none
        ? Center(
            child: Text(
              archivedCount == 0
                  ? 'No conversations yet.'
                  : 'Every conversation is archived.',
            ),
          )
        : ListView.builder(
            // Room for the button over the last row.
            padding: const EdgeInsets.only(bottom: 88),
            itemCount: items.length,
            itemBuilder: (context, i) => items[i],
          );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (!searching && archivedCount > 0)
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 16),
            child: Align(
              alignment: AlignmentDirectional.centerStart,
              child: FilterChip(
                label: Text('Archived ($archivedCount)'),
                selected: _archived,
                onSelected: (selected) => setState(() => _archived = selected),
              ),
            ),
          ),
        Expanded(child: list),
      ],
    );
  }
}

/// A conversation's row: its title, its relative updated time, a pin icon, and a waiting icon
/// while an extension's dialog for it is showing or queued.
class ConversationTile extends StatelessWidget {
  const ConversationTile({
    super.key,
    required this.row,
    required this.selected,
    required this.now,
    required this.padding,
    required this.onTap,
    required this.onLongPress,
    this.fullTitle = false,
    this.excerpt,
  });

  final UiConversationMeta row;
  final bool selected;
  final DateTime now;
  final EdgeInsetsGeometry padding;
  final VoidCallback onTap;
  final VoidCallback onLongPress;

  /// The title wraps in full rather than being cut to one line.
  final bool fullTitle;

  /// A search's matching message, under the title.
  final Widget? excerpt;

  @override
  Widget build(BuildContext context) => ListTile(
    contentPadding: padding,
    selected: selected,
    title: _title(),
    subtitle: Text(
      relativeTime(
        DateTime.fromMillisecondsSinceEpoch(row.updatedMs.toInt()),
        now,
      ),
    ),
    trailing: row.waiting || row.pinned
        ? Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              if (row.waiting)
                Icon(
                  Icons.pending_actions,
                  color: Theme.of(context).colorScheme.primary,
                  semanticLabel: 'Waiting for you',
                ),
              if (row.pinned)
                const Icon(Icons.push_pin, semanticLabel: 'Pinned'),
            ],
          )
        : null,
    onTap: onTap,
    onLongPress: onLongPress,
  );

  /// The title, with a search's excerpt directly under it.
  Widget _title() {
    final title = row.title.isEmpty
        ? const Text('Untitled')
        : ConversationTitle(row.title, full: fullTitle);
    final excerpt = this.excerpt;
    return excerpt == null
        ? title
        : Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [title, excerpt],
          );
  }
}

/// Asks Rust to show a conversation ([open]); [id] `null`: a new one. A refusal shows Rust's
/// message on [messenger] (`model_unavailable` for a new one, the default model gone, after the
/// user cancelled the required picker: `newConversationWithPick`).
Future<void> requestConversation(
  ScaffoldMessengerState? messenger,
  String? id,
  Future<String> Function() open, {
  void Function(String? id)? onRequest,
  VoidCallback? onRequestFailed,
  required void Function(String id) onOpen,
}) async {
  onRequest?.call(id);
  final String shown;
  try {
    shown = await open();
  } catch (e) {
    onRequestFailed?.call();
    messenger?.showSnackBar(
      SnackBar(content: Text(e is UiError ? e.message : '$e')),
    );
    return;
  }
  onOpen(shown);
}

/// The long-press sheet of a conversation row (Material's `showModalBottomSheet`):
/// **Rename** ([renameConversation]), **Pin**/**Unpin** and **Archive**/**Unarchive**. A
/// refusal shows Rust's message. Archiving shows **Archived** with **Undo**, after
/// [onArchived].
Future<void> conversationActions(
  BuildContext context,
  Gateway gateway,
  UiConversationMeta row, {
  VoidCallback? onArchived,
}) async {
  final messenger = ScaffoldMessenger.maybeOf(context);
  final action = await showModalBottomSheet<String>(
    context: context,
    builder: (context) => SafeArea(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          ListTile(
            leading: const Icon(Icons.edit_outlined),
            title: const Text('Rename'),
            onTap: () => Navigator.pop(context, 'rename'),
          ),
          ListTile(
            leading: Icon(
              row.pinned ? Icons.push_pin : Icons.push_pin_outlined,
            ),
            title: Text(row.pinned ? 'Unpin' : 'Pin'),
            onTap: () => Navigator.pop(context, 'pin'),
          ),
          ListTile(
            leading: Icon(
              row.archived ? Icons.unarchive_outlined : Icons.archive_outlined,
            ),
            title: Text(row.archived ? 'Unarchive' : 'Archive'),
            onTap: () => Navigator.pop(context, 'archive'),
          ),
        ],
      ),
    ),
  );
  // A route (a notification) may have closed the drawer meanwhile.
  if (!context.mounted) return;
  switch (action) {
    case 'pin':
      await _setMeta(messenger, gateway, row.id, pinned: !row.pinned);
    case 'rename':
      await renameConversation(context, gateway, id: row.id, title: row.title);
    case 'archive':
      final done = await _setMeta(
        messenger,
        gateway,
        row.id,
        archived: !row.archived,
      );
      if (!done || row.archived) return;
      onArchived?.call();
      messenger
        ?..hideCurrentSnackBar()
        ..showSnackBar(
          SnackBar(
            content: const Text('Archived'),
            // A snackbar with an action stays until dismissed unless told otherwise.
            persist: false,
            action: SnackBarAction(
              label: 'Undo',
              onPressed: () => unawaited(
                _setMeta(messenger, gateway, row.id, archived: false),
              ),
            ),
          ),
        );
  }
}

/// Archives conversation [id], or unarchives it. A refusal shows Rust's message.
Future<void> setArchived(
  BuildContext context,
  Gateway gateway,
  String id, {
  required bool archived,
}) => _setMeta(
  ScaffoldMessenger.maybeOf(context),
  gateway,
  id,
  archived: archived,
);

/// Asks for a new title for conversation [id], now titled [title], and sets it. A refusal shows
/// Rust's message.
Future<void> renameConversation(
  BuildContext context,
  Gateway gateway, {
  required String id,
  required String title,
}) async {
  final messenger = ScaffoldMessenger.maybeOf(context);
  final renamed = await showDialog<String>(
    context: context,
    builder: (_) => _RenameDialog(title: title),
  );
  if (renamed != null) {
    await _setMeta(messenger, gateway, id, title: renamed);
  }
}

/// Whether Rust took the change; a refusal is shown.
Future<bool> _setMeta(
  ScaffoldMessengerState? messenger,
  Gateway gateway,
  String id, {
  String? title,
  bool? pinned,
  bool? archived,
}) async {
  try {
    await gateway.setConversationMeta(
      id,
      title: title,
      pinned: pinned,
      archived: archived,
    );
    return true;
  } catch (e) {
    messenger?.showSnackBar(
      SnackBar(content: Text(e is UiError ? e.message : '$e')),
    );
    return false;
  }
}

/// A conversation's title, runtime-reported (F14): plain text in an [AgentContentFrame], one
/// line unless [full], never Markdown, so it cannot pass for PiDroid's own chrome.
class ConversationTitle extends StatelessWidget {
  const ConversationTitle(this.title, {super.key, this.full = false});

  final String title;
  final bool full;

  @override
  Widget build(BuildContext context) => AgentContentFrame(
    child: Text(
      title,
      maxLines: full ? null : 1,
      softWrap: full,
      overflow: full ? null : TextOverflow.ellipsis,
    ),
  );
}

/// Asks for a new title (Rust checks it: one plain line of at most 200 bytes).
class _RenameDialog extends StatefulWidget {
  const _RenameDialog({required this.title});

  final String title;

  @override
  State<_RenameDialog> createState() => _RenameDialogState();
}

class _RenameDialogState extends State<_RenameDialog> {
  late final _controller = TextEditingController(text: widget.title);

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  void _save() => Navigator.pop(context, _controller.text.trim());

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: const Text('Rename'),
    content: TextField(
      controller: _controller,
      autofocus: true,
      maxLines: 1,
      onSubmitted: (_) => _save(),
    ),
    actions: [
      TextButton(
        onPressed: () => Navigator.pop(context),
        child: const Text('Cancel'),
      ),
      TextButton(onPressed: _save, child: const Text('Save')),
    ],
  );
}
