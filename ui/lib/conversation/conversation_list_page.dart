import 'dart:async';

// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:intl/intl.dart';

import '../agent_frame.dart';
import '../gateway/gateway.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';

/// Chat's conversation list (plan 1d Task 17): a search field that filters the titles here,
/// case-insensitively; one row per conversation, pinned first (then Rust's order, the most
/// recently updated first), with its title, its relative updated time and a pin icon; a long
/// press offers **Rename** and **Pin**/**Unpin**; a **New conversation** button.
///
/// The list and the selection live in Rust ([Gateway.conversations],
/// [Gateway.openConversation]); a tap opens the conversation there, then calls [onOpen].
/// Titles are runtime-reported (F14): each sits in an [AgentContentFrame] as one plain line.
class ConversationListPage extends StatefulWidget {
  const ConversationListPage({
    super.key,
    required this.gateway,
    required this.onOpen,
    this.onRequest,
    this.onRequestFailed,
  });

  final Gateway gateway;

  /// Called with a conversation's id once Rust shows it.
  final void Function(String id) onOpen;

  /// Called before Rust is asked to show conversation `id` (`null`: a new one), so what
  /// belongs to the conversation shown before (the composer's staged files) goes at once.
  final void Function(String? id)? onRequest;

  /// Called when the request [onRequest] announced failed: Rust still shows the conversation
  /// before.
  final void Function()? onRequestFailed;

  @override
  State<ConversationListPage> createState() => _ConversationListPageState();
}

class _ConversationListPageState extends State<ConversationListPage> {
  List<UiConversationMeta> _rows = const [];
  String _query = '';
  StreamSubscription<List<UiConversationMeta>>? _sub;

  Gateway get _gateway => widget.gateway;

  @override
  void initState() {
    super.initState();
    _sub = _gateway.conversations().listen(
      (rows) => setState(() => _rows = rows),
      onError: (Object _) {},
    );
  }

  @override
  void dispose() {
    _sub?.cancel();
    super.dispose();
  }

  void _tell(Object e) {
    if (!mounted) return;
    ScaffoldMessenger.maybeOf(
      context,
    )?.showSnackBar(SnackBar(content: Text(e is UiError ? e.message : '$e')));
  }

  Future<void> _open(String id) async {
    widget.onRequest?.call(id);
    try {
      await _gateway.openConversation(id);
    } catch (e) {
      widget.onRequestFailed?.call();
      _tell(e);
      return;
    }
    widget.onOpen(id);
  }

  Future<void> _new() async {
    widget.onRequest?.call(null);
    final String id;
    try {
      id = await _gateway.newConversation();
    } catch (e) {
      widget.onRequestFailed?.call();
      _tell(e);
      return;
    }
    widget.onOpen(id);
  }

  Future<void> _meta(String id, {String? title, bool? pinned}) async {
    try {
      await _gateway.setConversationMeta(id, title: title, pinned: pinned);
    } catch (e) {
      _tell(e);
    }
  }

  /// The long-press actions, in a modal bottom sheet (Material's `showModalBottomSheet`).
  Future<void> _actions(UiConversationMeta row) async {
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
    if (!mounted) return;
    switch (action) {
      case 'pin':
        await _meta(row.id, pinned: !row.pinned);
      case 'rename':
        final title = await showDialog<String>(
          context: context,
          builder: (_) => _RenameDialog(title: row.title),
        );
        if (title != null) await _meta(row.id, title: title);
    }
  }

  @override
  Widget build(BuildContext context) {
    final query = _query.toLowerCase();
    final rows = [
      for (final pinned in [true, false])
        for (final r in _rows)
          if (r.pinned == pinned && r.title.toLowerCase().contains(query)) r,
    ];
    final now = DateTime.now();
    return Stack(
      children: [
        Column(
          children: [
            Padding(
              padding: const EdgeInsets.fromLTRB(12, 8, 12, 4),
              child: SearchBar(
                hintText: 'Search conversations',
                leading: const Icon(Icons.search),
                onChanged: (q) => setState(() => _query = q),
              ),
            ),
            Expanded(
              child: ListView.builder(
                padding: const EdgeInsets.only(bottom: 88),
                itemCount: rows.length,
                itemBuilder: (context, i) {
                  final r = rows[i];
                  return ListTile(
                    key: ValueKey(r.id),
                    title: r.title.isEmpty
                        ? const Text('Untitled')
                        : ConversationTitle(r.title),
                    subtitle: Text(
                      relativeTime(
                        DateTime.fromMillisecondsSinceEpoch(
                          r.updatedMs.toInt(),
                        ),
                        now,
                      ),
                    ),
                    trailing: r.pinned
                        ? const Icon(Icons.push_pin, semanticLabel: 'Pinned')
                        : null,
                    onTap: () => _open(r.id),
                    onLongPress: () => _actions(r),
                  );
                },
              ),
            ),
          ],
        ),
        PositionedDirectional(
          end: 16,
          bottom: 16,
          child: FloatingActionButton.extended(
            onPressed: _new,
            icon: const Icon(Icons.add),
            label: const Text('New conversation'),
          ),
        ),
      ],
    );
  }
}

/// A conversation's title, runtime-reported (F14): one plain line in an [AgentContentFrame],
/// never Markdown, so it cannot pass for PiDroid's own chrome.
class ConversationTitle extends StatelessWidget {
  const ConversationTitle(this.title, {super.key});

  final String title;

  @override
  Widget build(BuildContext context) => AgentContentFrame(
    child: Text(
      title,
      maxLines: 1,
      softWrap: false,
      overflow: TextOverflow.ellipsis,
    ),
  );
}

/// [t] relative to [now], short: `now`, `5 min`, `3 h`, then the weekday within a week, the
/// day and month within the year, else the date (`intl`'s locale formats).
String relativeTime(DateTime t, DateTime now) {
  final d = now.difference(t);
  if (d.inMinutes < 1) return 'now';
  if (d.inHours < 1) return '${d.inMinutes} min';
  if (d.inDays < 1) return '${d.inHours} h';
  if (d.inDays < 7) return DateFormat.E().format(t);
  if (t.year == now.year) return DateFormat.MMMd().format(t);
  return DateFormat.yMMMd().format(t);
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
