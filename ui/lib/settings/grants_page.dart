import 'dart:async';

// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import '../trusted/shield.dart';
import 'settings_page.dart';

/// Settings → Permissions (design "Settings", B9): the grants in force in two groups,
/// **Everywhere** (Always and 1 hour), then one block per conversation thread (its "This
/// conversation" grants), headed by the thread's title from the conversation list (untrusted
/// display text; `In a conversation` when it has none or is not listed), its root id small
/// under it, and **Revoke all**. Each row: Rust's sentence, the verb and path in monospace,
/// Rust's status line, the saved-keys note, and **Revoke**. Paths can be agent-chosen: plain
/// text only. Holds the overlay shield ([CardShield]) on [host] while open (Decision 15,
/// amended).
///
/// With [pathPrefix] (Settings → Device access's link, P22) it lists only the grants at that
/// path or below it, headed `Permissions for <title>`. Its thread blocks have no **Revoke
/// all**: that revokes the whole thread's grants, hidden ones too; each row keeps **Revoke**.
class GrantsPage extends StatefulWidget {
  const GrantsPage({
    super.key,
    required this.gateway,
    required this.host,
    this.pathPrefix,
    this.title,
  });

  final Gateway gateway;
  final Host host;

  /// Only the grants whose path is this or below it (a device source's root).
  final String? pathPrefix;

  /// The source's name, for the heading `Permissions for <title>`.
  final String? title;

  @override
  State<GrantsPage> createState() => _GrantsPageState();
}

class _GrantsPageState extends State<GrantsPage> {
  List<UiGrant>? _grants;
  String? _error;
  final _busy = <int>{};

  /// Threads whose "Revoke all" is in flight.
  final _busyThreads = <String>{};

  /// Conversation titles by id (a thread's root id is its conversation's id), from the
  /// runtime's list.
  Map<String, String> _titles = const {};
  StreamSubscription<List<UiConversationMeta>>? _titlesSub;

  @override
  void initState() {
    super.initState();
    CardShield.acquire(widget.host);
    _titlesSub = widget.gateway.conversations().listen(
      (rows) => setState(() => _titles = {for (final r in rows) r.id: r.title}),
      onError: (Object _) {},
    );
    _load();
  }

  @override
  void didUpdateWidget(covariant GrantsPage old) {
    super.didUpdateWidget(old);
    if (old.host != widget.host) {
      CardShield.acquire(widget.host);
      CardShield.release(old.host);
    }
  }

  @override
  void dispose() {
    _titlesSub?.cancel();
    CardShield.release(widget.host);
    super.dispose();
  }

  /// [path] is [GrantsPage.pathPrefix] or below it (a path segment boundary, so
  /// `/device/calendarx` is not below `/device/calendar`); every path without a prefix.
  bool _shown(String path) => switch (widget.pathPrefix) {
    null => true,
    final prefix =>
      path == prefix ||
          path.startsWith(prefix.endsWith('/') ? prefix : '$prefix/'),
  };

  Future<void> _load() async {
    try {
      final grants = await widget.gateway.grants();
      if (mounted) {
        setState(() {
          _grants = [
            for (final g in grants)
              if (_shown(g.path)) g,
          ];
          _error = null;
        });
      }
    } on UiError catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  Future<void> _revoke(int id) async {
    if (!_busy.add(id)) return;
    setState(() {});
    try {
      await widget.gateway.revokeGrant(id);
    } on UiError catch (e) {
      if (mounted) setState(() => _error = e.message);
    } finally {
      _busy.remove(id);
    }
    await _load();
  }

  Future<void> _revokeThread(String thread) async {
    if (!_busyThreads.add(thread)) return;
    setState(() {});
    try {
      await widget.gateway.revokeThreadGrants(thread);
    } on UiError catch (e) {
      if (mounted) setState(() => _error = e.message);
    } finally {
      _busyThreads.remove(thread);
    }
    await _load();
  }

  /// A thread block's heading: the conversation's title, or `In a conversation` when it has
  /// none or is not in the list (Review Focus 5).
  String _threadHeading(String thread) {
    final title = _oneLine(_titles[thread] ?? '');
    return title.isEmpty ? 'In a conversation' : 'In “$title”';
  }

  /// Line breaks, control and bidi characters (the runtime's title is untrusted) folded to
  /// single spaces, trimmed: the title cannot draw a line that reads as a heading of this page.
  static String _oneLine(String s) => s
      .replaceAll(
        RegExp(
          r'[\u0000-\u001F\u007F-\u009F\u061C\u200B-\u200F\u2028-\u202E'
          r'\u2066-\u2069\uFEFF]+',
        ),
        ' ',
      )
      .replaceAll(RegExp(r'\s+'), ' ')
      .trim();

  @override
  Widget build(BuildContext context) {
    final grants = _grants ?? const <UiGrant>[];
    final theme = Theme.of(context);
    final heading = theme.textTheme.titleSmall;
    final everywhere = [
      for (final g in grants)
        if (g.conversation == null) g,
    ];
    // One block per thread, in Rust's order of first appearance.
    final threads = <String, List<UiGrant>>{};
    for (final g in grants) {
      if (g.conversation case final thread?) {
        (threads[thread] ??= []).add(g);
      }
    }
    return SectionScaffold(
      title: switch (widget.title) {
        null => 'Permissions',
        final title => 'Permissions for $title',
      },
      body: ListView(
        padding: const EdgeInsets.all(16),
        children: [
          if (_error case final error?) ErrorLine(error),
          if (_grants != null && grants.isEmpty)
            const Text('No permissions granted.'),
          if (everywhere.isNotEmpty) ...[
            Text('Everywhere', style: heading),
            const SizedBox(height: 8),
            for (final g in everywhere) _row(g, theme),
          ],
          for (final MapEntry(key: thread, value: rows) in threads.entries)
            Column(
              key: ValueKey('thread-$thread'),
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                const SizedBox(height: 16),
                Row(
                  children: [
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          // The title is the runtime's display text (untrusted): plain.
                          Text(
                            _threadHeading(thread),
                            style: heading,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                          Text(
                            thread,
                            style: theme.textTheme.bodySmall?.copyWith(
                              color: theme.colorScheme.onSurfaceVariant,
                            ),
                          ),
                        ],
                      ),
                    ),
                    // Filtered, the block shows part of the thread: no Revoke all.
                    if (widget.pathPrefix == null)
                      TextButton(
                        onPressed: _busyThreads.contains(thread)
                            ? null
                            : () => _revokeThread(thread),
                        child: const Text('Revoke all'),
                      ),
                  ],
                ),
                const SizedBox(height: 8),
                for (final g in rows) _row(g, theme),
              ],
            ),
        ],
      ),
    );
  }

  Widget _row(UiGrant g, ThemeData theme) => Card(
    key: ValueKey(g.id),
    child: Padding(
      padding: const EdgeInsets.all(12),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          // Rust's sentence, the grant itself in monospace, then Rust's status line.
          Text(g.sentence),
          const SizedBox(height: 4),
          Text(
            '${g.verb} ${g.path}',
            style: theme.textTheme.bodySmall?.copyWith(fontFamily: 'monospace'),
          ),
          const SizedBox(height: 4),
          Text(g.status),
          // Rust's line naming the saved keys this grant lets requests use (C22).
          if (g.keysNote case final note?)
            Text(note, key: ValueKey('keys-note-${g.id}')),
          Align(
            alignment: AlignmentDirectional.centerEnd,
            child: TextButton(
              onPressed: _busy.contains(g.id) ? null : () => _revoke(g.id),
              child: const Text('Revoke'),
            ),
          ),
        ],
      ),
    ),
  );
}
