import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'conversation/conversation_list_page.dart';
import 'conversation/model_picker.dart' show newConversationWithPick;
import 'gateway/gateway.dart';
import 'host.dart';
import 'src/rust/ui/api/types.dart';

/// The shell's destinations, in drawer order (was `_Tab`).
enum ShellTab { home, inbox, chat, settings }

/// The shell's navigation drawer (Material 3 [NavigationDrawer] in [Scaffold.drawer], as in
/// Flutter 3.50.1's `navigation_drawer.dart` example): the header, Home, Inbox (with a
/// badge counting what waits in it), Chats and Settings, then **New conversation** and one
/// [ConversationTile] per conversation ([orderedConversations]). Chats opens the full-screen
/// list ([onChats]), which has the search. A long press on a row offers **Rename** and
/// **Pin**/**Unpin**, **Archive** ([conversationActions]). Archived conversations are left
/// out.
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
    required this.onChats,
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

  /// Called for the Chats destination.
  final VoidCallback onChats;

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

  /// [requestConversation], then the drawer closes, after a refusal too.
  Future<void> _request(String? id, Future<String> Function() open) =>
      requestConversation(
        ScaffoldMessenger.maybeOf(context),
        id,
        open,
        onRequest: widget.onRequest,
        onRequestFailed: () {
          widget.onRequestFailed?.call();
          _close();
        },
        onOpen: (shown) {
          widget.onOpen(shown);
          _close();
        },
      );

  void _destination(int i) {
    _close();
    final tab = ShellTab.values[i];
    tab == ShellTab.chat ? widget.onChats() : widget.onDestination(tab);
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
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
          icon: InboxCountBadge(
            count: waiting,
            child: const Icon(Icons.inbox_outlined),
          ),
          selectedIcon: InboxCountBadge(
            count: waiting,
            child: const Icon(Icons.inbox),
          ),
          label: const Text('Inbox'),
        ),
        const NavigationDrawerDestination(
          icon: Icon(Icons.chat_bubble_outline),
          selectedIcon: Icon(Icons.chat_bubble),
          label: Text('Chats'),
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
        // Archived conversations are on the Chats page only.
        for (final r in orderedConversations(_rows).where((r) => !r.archived))
          ConversationTile(
            key: ValueKey(r.id),
            row: r,
            selected: r.id == widget.shownId,
            now: now,
            padding: const EdgeInsets.symmetric(horizontal: 28),
            onTap: () => _request(r.id, () async {
              await _gateway.openConversation(r.id);
              return r.id;
            }),
            // The drawer covers the snackbar's Undo, so it closes.
            onLongPress: () =>
                conversationActions(context, _gateway, r, onArchived: _close),
          ),
      ],
    );
  }
}

/// [child] with a badge counting what waits in the Inbox; no badge at zero.
class InboxCountBadge extends StatelessWidget {
  const InboxCountBadge({
    super.key,
    required this.count,
    this.offset,
    required this.child,
  });

  final int count;

  /// As [Badge.offset].
  final Offset? offset;

  final Widget child;

  /// The cap the app bar puts on its title's text scale: above it, the badge covers the icon
  /// it sits on and reaches the text beside it.
  static const _maxTextScale = 1.34;

  @override
  Widget build(BuildContext context) => MediaQuery.withClampedTextScaling(
    maxScaleFactor: _maxTextScale,
    child: Badge.count(
      count: count,
      maxCount: 99,
      isLabelVisible: count > 0,
      offset: offset,
      child: child,
    ),
  );
}
