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

/// Said while the list has no room for another row.
const chatListFull =
    'The chat list is full. New chats open and keep their messages, but '
    "aren't added to the list.";

/// [chatListFull] while [gateway] says the list is full.
class ChatListFullLine extends StatefulWidget {
  const ChatListFullLine({super.key, required this.gateway});

  final Gateway gateway;

  @override
  State<ChatListFullLine> createState() => _ChatListFullLineState();
}

class _ChatListFullLineState extends State<ChatListFullLine> {
  late final _full = widget.gateway.conversationsFull();

  @override
  Widget build(BuildContext context) => StreamBuilder<bool>(
    stream: _full,
    initialData: false,
    builder: (context, snapshot) => snapshot.data ?? false
        ? const Padding(
            padding: EdgeInsets.fromLTRB(16, 4, 16, 8),
            child: Text(chatListFull),
          )
        : const SizedBox.shrink(),
  );
}

/// What [ConversationListPage] pops with: the conversation to show, or a new one (`id` null),
/// and the message to show it at, for one found by its text (`entryId`).
typedef ConversationChoice = ({String? id, String? entryId});

/// Every conversation, full screen, with whole titles and a search: the conversations whose
/// title matches, at once, then under **In messages** those that match in their text only
/// ([ConversationSearch]), each group in the list's order. A tap on a row or **New conversation** pops the page with a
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
            ChatListFullLine(gateway: widget.gateway),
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
    final titled = <UiConversationMeta>[];
    final inText = <UiConversationMeta>[];
    for (final r in orderedConversations(widget.conversations.value)) {
      if (titleMatches(r.title, words)) {
        titled.add(r);
      } else if (hits.containsKey(r.id)) {
        inText.add(r);
      }
    }
    final now = DateTime.now();
    Widget tile(UiConversationMeta r, [UiConversationHit? hit]) =>
        ConversationTile(
          key: ValueKey(r.id),
          row: r,
          selected: r.id == widget.shownId,
          now: now,
          fullTitle: true,
          excerpt: hit == null ? null : SearchExcerpt(hit, words: words),
          padding: const EdgeInsets.symmetric(horizontal: 16),
          onTap: () => Navigator.pop<ConversationChoice>(context, (
            id: r.id,
            entryId: hit?.entryId,
          )),
          onLongPress: () => conversationActions(context, widget.gateway, r),
        );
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
    final none = titled.isEmpty && inText.isEmpty;
    if (words.isEmpty && none) {
      return const Center(child: Text('No conversations yet.'));
    }
    final items = <Widget>[
      if (inText.isNotEmpty && titled.isNotEmpty) heading('In titles'),
      for (final r in titled) tile(r),
      if (inText.isNotEmpty) heading('In messages'),
      for (final r in inText) tile(r, hits[r.id]),
      if (state == TextSearch.searching) line('Searching messages…'),
      if (state == TextSearch.failed) line("Couldn't search message text."),
      if (_search.found?.partial ?? false)
        line('Only part of your history was searched.'),
      if (none && (state == TextSearch.off || state == TextSearch.done))
        line('No conversations match.'),
    ];
    return ListView.builder(
      // Room for the button over the last row.
      padding: const EdgeInsets.only(bottom: 88),
      itemCount: items.length,
      itemBuilder: (context, i) => items[i],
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
/// **Rename** ([renameConversation]) and **Pin**/**Unpin**. A refusal shows Rust's message.
Future<void> conversationActions(
  BuildContext context,
  Gateway gateway,
  UiConversationMeta row,
) async {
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
  }
}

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

Future<void> _setMeta(
  ScaffoldMessengerState? messenger,
  Gateway gateway,
  String id, {
  String? title,
  bool? pinned,
}) async {
  try {
    await gateway.setConversationMeta(id, title: title, pinned: pinned);
  } catch (e) {
    messenger?.showSnackBar(
      SnackBar(content: Text(e is UiError ? e.message : '$e')),
    );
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
