import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../agent_frame.dart';
import '../gateway/gateway.dart';
import '../relative_time.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';

/// [rows] as every list of conversations shows them: pinned first, then Rust's order (the most
/// recently updated first).
List<UiConversationMeta> orderedConversations(List<UiConversationMeta> rows) =>
    [
      for (final pinned in [true, false])
        for (final r in rows)
          if (r.pinned == pinned) r,
    ];

/// What [ConversationListPage] pops with: the conversation to show, or a new one (`id` null).
typedef ConversationChoice = ({String? id});

/// Every conversation, full screen, with whole titles and a search that filters them by title,
/// case-insensitively. A tap on a row or **New conversation** pops the page with a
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

  @override
  Widget build(BuildContext context) {
    final query = _query.toLowerCase();
    return Scaffold(
      appBar: AppBar(title: const Text('Chats')),
      floatingActionButton: FloatingActionButton.extended(
        onPressed: () => Navigator.pop<ConversationChoice>(context, (id: null)),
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
                onChanged: (q) => setState(() => _query = q),
              ),
            ),
            Expanded(
              child: ValueListenableBuilder(
                valueListenable: widget.conversations,
                builder: (context, all, _) {
                  final rows = [
                    for (final r in orderedConversations(all))
                      if (r.title.toLowerCase().contains(query)) r,
                  ];
                  if (rows.isEmpty) {
                    return Center(
                      child: Text(
                        query.isEmpty
                            ? 'No conversations yet.'
                            : 'No conversation titles match.',
                      ),
                    );
                  }
                  final now = DateTime.now();
                  return ListView.builder(
                    // Room for the button over the last row.
                    padding: const EdgeInsets.only(bottom: 88),
                    itemCount: rows.length,
                    itemBuilder: (context, i) {
                      final r = rows[i];
                      return ConversationTile(
                        key: ValueKey(r.id),
                        row: r,
                        selected: r.id == widget.shownId,
                        now: now,
                        fullTitle: true,
                        padding: const EdgeInsets.symmetric(horizontal: 16),
                        onTap: () => Navigator.pop<ConversationChoice>(
                          context,
                          (id: r.id),
                        ),
                        onLongPress: () =>
                            conversationActions(context, widget.gateway, r),
                      );
                    },
                  );
                },
              ),
            ),
          ],
        ),
      ),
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
  });

  final UiConversationMeta row;
  final bool selected;
  final DateTime now;
  final EdgeInsetsGeometry padding;
  final VoidCallback onTap;
  final VoidCallback onLongPress;

  /// The title wraps in full rather than being cut to one line.
  final bool fullTitle;

  @override
  Widget build(BuildContext context) => ListTile(
    contentPadding: padding,
    selected: selected,
    title: row.title.isEmpty
        ? const Text('Untitled')
        : ConversationTitle(row.title, full: fullTitle),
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
