// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:intl/intl.dart';

import '../agent_frame.dart';
import '../gateway/gateway.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';

/// The long-press sheet of a conversation row (Material's `showModalBottomSheet`):
/// **Rename** (Rust checks the title) and **Pin**/**Unpin**. A refusal shows Rust's message.
Future<void> conversationActions(
  BuildContext context,
  Gateway gateway,
  UiConversationMeta row,
) async {
  final messenger = ScaffoldMessenger.maybeOf(context);
  Future<void> meta({String? title, bool? pinned}) async {
    try {
      await gateway.setConversationMeta(row.id, title: title, pinned: pinned);
    } catch (e) {
      messenger?.showSnackBar(
        SnackBar(content: Text(e is UiError ? e.message : '$e')),
      );
    }
  }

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
      await meta(pinned: !row.pinned);
    case 'rename':
      final title = await showDialog<String>(
        context: context,
        builder: (_) => _RenameDialog(title: row.title),
      );
      if (title != null) await meta(title: title);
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
