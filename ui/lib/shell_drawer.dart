import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'conversation/conversation_list_page.dart';
import 'conversation/model_picker.dart' show newConversationWithPick;
import 'gateway/gateway.dart';
import 'host.dart';
import 'relative_time.dart';
import 'src/rust/ui/api.dart';
import 'src/rust/ui/api/types.dart';

/// The shell's destinations, in drawer order (was `_Tab`).
enum ShellTab { home, inbox, chat, settings }

/// The shell's navigation drawer (Material 3 [NavigationDrawer] in [Scaffold.drawer], as in
/// Flutter 3.50.1's `navigation_drawer.dart` example): the header, Home, Inbox (with a
/// badge counting what waits in it), Chat and Settings, then **New conversation**, a search field that filters
/// the titles here case-insensitively, and one row per conversation, pinned first (then Rust's
/// order, the most recently updated first), with its title, its relative updated time and a
/// pin icon, and a waiting icon while an extension's dialog for it is showing or queued. A long
/// press on a row offers **Rename** and **Pin**/**Unpin** ([conversationActions]).
///
/// The list and the selection live in Rust ([Gateway.conversations],
/// [Gateway.openConversation]); a tap opens the conversation there, then calls [onOpen].
/// Titles are runtime-reported (F14): each sits in an [AgentContentFrame] as one plain line.
/// After a destination or an open, the drawer closes itself; after a refused open too, so the
/// reason shows in the snackbar.
class ShellDrawer extends StatefulWidget {
  const ShellDrawer({
    super.key,
    required this.gateway,
    required this.host,
    required this.selected,
    required this.waiting,
    this.editsWaiting = false,
    required this.shownId,
    required this.onDestination,
    required this.onOpen,
    this.onRequest,
    this.onRequestFailed,
  });

  final Gateway gateway;
  final Host host;
  final ShellTab selected;

  /// What waits in the Inbox for an answer: the badge on Inbox.
  final int waiting;

  /// A change to PiDroid's own code waits to be checked: Settings carries a badge.
  final bool editsWaiting;

  /// The conversation Rust shows: its row is `selected`.
  final String? shownId;
  final ValueChanged<ShellTab> onDestination;

  /// Called with a conversation's id once Rust shows it (a row, or New conversation).
  final void Function(String id) onOpen;

  /// Called before Rust is asked to show conversation `id` (`null`: a new one), so nothing
  /// can act on the conversation being left (the composer's Send and Stop turn off).
  final void Function(String? id)? onRequest;

  /// Called when the request [onRequest] announced failed: Rust still shows the conversation
  /// before.
  final VoidCallback? onRequestFailed;

  @override
  State<ShellDrawer> createState() => _ShellDrawerState();
}

class _ShellDrawerState extends State<ShellDrawer> {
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

  /// Closes the drawer unless something else (a route) already did.
  void _close() {
    if (mounted) Scaffold.maybeOf(context)?.closeDrawer();
  }

  /// Asks Rust to show a conversation ([open]); [id] `null`: a new one. A refusal shows Rust's
  /// message (`model_unavailable` for a new one, the default model gone, after the user
  /// cancelled the required picker: [newConversationWithPick]).
  Future<void> _request(String? id, Future<String> Function() open) async {
    final messenger = ScaffoldMessenger.maybeOf(context);
    widget.onRequest?.call(id);
    final String shown;
    try {
      shown = await open();
    } catch (e) {
      widget.onRequestFailed?.call();
      _close();
      messenger?.showSnackBar(
        SnackBar(content: Text(e is UiError ? e.message : '$e')),
      );
      return;
    }
    widget.onOpen(shown);
    _close();
  }

  void _destination(int i) {
    widget.onDestination(ShellTab.values[i]);
    _close();
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final query = _query.toLowerCase();
    final rows = [
      for (final pinned in [true, false])
        for (final r in _rows)
          if (r.pinned == pinned && r.title.toLowerCase().contains(query)) r,
    ];
    final now = DateTime.now();
    final waiting = widget.waiting;
    return NavigationDrawer(
      selectedIndex: widget.selected.index,
      onDestinationSelected: _destination,
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(28, 16, 16, 10),
          child: Text('PiDroid', style: theme.textTheme.titleSmall),
        ),
        const NavigationDrawerDestination(
          icon: Icon(Icons.home_outlined),
          selectedIcon: Icon(Icons.home),
          label: Text('Home'),
        ),
        NavigationDrawerDestination(
          icon: Badge.count(
            count: waiting,
            isLabelVisible: waiting > 0,
            child: const Icon(Icons.inbox_outlined),
          ),
          selectedIcon: Badge.count(
            count: waiting,
            isLabelVisible: waiting > 0,
            child: const Icon(Icons.inbox),
          ),
          label: const Text('Inbox'),
        ),
        const NavigationDrawerDestination(
          icon: Icon(Icons.chat_bubble_outline),
          selectedIcon: Icon(Icons.chat_bubble),
          label: Text('Chat'),
        ),
        NavigationDrawerDestination(
          icon: Badge(
            key: const ValueKey('settings-badge'),
            isLabelVisible: widget.editsWaiting,
            child: const Icon(Icons.settings_outlined),
          ),
          selectedIcon: Badge(
            key: const ValueKey('settings-badge'),
            isLabelVisible: widget.editsWaiting,
            child: const Icon(Icons.settings),
          ),
          label: const Text('Settings'),
        ),
        const Padding(
          padding: EdgeInsets.symmetric(horizontal: 28, vertical: 8),
          child: Divider(),
        ),
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 4),
          child: FilledButton.tonalIcon(
            onPressed: () => _request(
              null,
              () =>
                  newConversationWithPick(context, _gateway, host: widget.host),
            ),
            icon: const Icon(Icons.add),
            label: const Text('New conversation'),
          ),
        ),
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 8, 16, 4),
          child: SearchBar(
            hintText: 'Search conversations',
            leading: const Icon(Icons.search),
            elevation: const WidgetStatePropertyAll(0),
            onChanged: (q) => setState(() => _query = q),
          ),
        ),
        for (final r in rows)
          ListTile(
            key: ValueKey(r.id),
            contentPadding: const EdgeInsets.symmetric(horizontal: 28),
            selected: r.id == widget.shownId,
            title: r.title.isEmpty
                ? const Text('Untitled')
                : ConversationTitle(r.title),
            subtitle: Text(
              relativeTime(
                DateTime.fromMillisecondsSinceEpoch(r.updatedMs.toInt()),
                now,
              ),
            ),
            trailing: r.waiting || r.pinned
                ? Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      if (r.waiting)
                        Icon(
                          Icons.pending_actions,
                          color: theme.colorScheme.primary,
                          semanticLabel: 'Waiting for you',
                        ),
                      if (r.pinned)
                        const Icon(Icons.push_pin, semanticLabel: 'Pinned'),
                    ],
                  )
                : null,
            onTap: () => _request(r.id, () async {
              await _gateway.openConversation(r.id);
              return r.id;
            }),
            onLongPress: () => conversationActions(context, _gateway, r),
          ),
      ],
    );
  }
}
