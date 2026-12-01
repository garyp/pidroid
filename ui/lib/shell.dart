import 'dart:async';

import 'package:flutter/foundation.dart';
// Flutter 3.47 deprecated this library for package:material_ui, a separate copy of Material.
// a2ui_flutter 0.5.0 and flutter_markdown_plus 1.0.12 build on this one, and one Theme must
// reach both, so the app stays on it.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_localizations/flutter_localizations.dart';

import 'composer.dart';
import 'conversation/conversation_list_page.dart';
import 'conversation/conversation_page.dart';
import 'gateway/gateway.dart';
import 'home/home_page.dart';
import 'host.dart';
import 'inbox/inbox_page.dart';
import 'settings/backup_page.dart';
import 'settings/settings_page.dart';
import 'src/rust/ui/api.dart';
import 'src/rust/ui/api/types.dart';
import 'trusted/approval_card.dart';

/// The app: Material 3, light and dark from the system.
class PidroidApp extends StatelessWidget {
  const PidroidApp({super.key, required this.gateway, required this.host});

  final Gateway gateway;
  final Host host;

  @override
  Widget build(BuildContext context) {
    const seed = Colors.indigo;
    return MaterialApp(
      title: 'PiDroid',
      theme: ThemeData(colorSchemeSeed: seed, brightness: Brightness.light),
      darkTheme: ThemeData(colorSchemeSeed: seed, brightness: Brightness.dark),
      themeMode: ThemeMode.system,
      // Material, Cupertino and widget strings (the date and time pickers of a surface's
      // DateTimeInput among them) follow the device's language, for every language Material
      // ships (Flutter docs, "Internationalizing Flutter apps"); the app's own text stays
      // English. Both are deprecated with this Material library in favour of
      // package:material_ui, which the app does not use (see the import above).
      // ignore: deprecated_member_use
      localizationsDelegates: GlobalMaterialLocalizations.delegates,
      supportedLocales: [
        // ignore: deprecated_member_use
        for (final l in kMaterialSupportedLanguages) Locale(l),
      ],
      home: PidroidShell(gateway: gateway, host: host),
    );
  }
}

/// Most files staged for one message (Rust refuses more).
const maxAttachments = 8;

/// A refused submission's snackbar: Rust's message for the refusals it words for the user
/// (`invalid`, `not_running`, `limit`), fixed text for anything else (Task 12's rule).
String sendFailure(Object e) => switch (e) {
  UiError(code: 'invalid' || 'not_running' || 'limit') => e.message,
  _ => "Couldn't send that; try again.",
};

/// The tabs, in [NavigationBar] order.
enum _Tab { home, inbox, chat, settings }

/// A conversation id in a `chat:<id>` route (as Kotlin's `Routes` accepts it).
final _conversationId = RegExp(r'^[A-Za-z0-9_-]{1,64}$');

/// The shell: Home, Inbox, Chat and Settings, with the composer under every tab but
/// Settings.
class PidroidShell extends StatefulWidget {
  const PidroidShell({super.key, required this.gateway, required this.host});

  final Gateway gateway;
  final Host host;

  @override
  State<PidroidShell> createState() => _PidroidShellState();
}

class _PidroidShellState extends State<PidroidShell> {
  _Tab _tab = _Tab.home;

  /// Chat shows the conversation list (else the conversation Rust shows).
  bool _chatList = false;

  /// The composer's text and staged files: here, so they survive Settings and tab switches.
  final _composer = ComposerState();
  late UiStatus _status;

  /// Whether a core is attached; while not, each resume subscribes again.
  bool _attached = false;

  /// Bumped on each resubscription, so the pages subscribe again too.
  int _generation = 0;
  int _approvals = 0;
  StreamSubscription<UiStatus>? _statusSub;
  StreamSubscription<UiInbox>? _inboxSub;
  StreamSubscription<String>? _routeSub;
  StreamSubscription<UiConversation>? _conversationSub;

  /// The conversation Rust shows (`null` before its first value): attachments are imported
  /// for it, and staged ones are dropped when it changes (they belong to their conversation).
  String? _shown;
  late final AppLifecycleListener _lifecycle;

  Gateway get _gateway => widget.gateway;

  @override
  void initState() {
    super.initState();
    _subscribe();
    _lifecycle = AppLifecycleListener(onResume: _resubscribeIfDetached);
    unawaited(widget.host.takeRoute().then(_route, onError: (Object _) {}));
    _routeSub = widget.host.routes().listen(_route);
  }

  @override
  void dispose() {
    _lifecycle.dispose();
    _statusSub?.cancel();
    _inboxSub?.cancel();
    _routeSub?.cancel();
    _conversationSub?.cancel();
    _composer.dispose();
    super.dispose();
  }

  static UiStatus _detached(Object e) => UiStatus(
    status: 'failed',
    error: e is UiError ? e.message : '$e',
    service: false,
  );

  void _subscribe() {
    _statusSub?.cancel();
    _inboxSub?.cancel();
    _conversationSub?.cancel();
    try {
      _status = _gateway.statusNow();
      _attached = true;
    } on UiError catch (e) {
      _status = _detached(e);
      _attached = false;
    }
    _statusSub = _gateway.status().listen(
      (s) {
        if (kDebugMode) debugPrint('PidroidUi status=${s.status}');
        setState(() {
          _status = s;
          _attached = true;
        });
      },
      onError: (Object e) {
        if (kDebugMode) debugPrint('PidroidUi status error: $e');
        setState(() {
          _status = _detached(e);
          _attached = false;
        });
      },
    );
    _inboxSub = _gateway.inbox().listen(
      (inbox) => setState(() => _approvals = inbox.approvals.length),
      onError: (Object _) {},
    );
    _conversationSub = _gateway.conversation().listen(
      (c) => _showing(c.conversationId),
      onError: (Object _) {},
    );
  }

  /// The files [_requesting] took out of the composer, with the conversation they belong to,
  /// until the request fails ([_requestFailed]) or another conversation is shown.
  ({String conversation, List<StagedAttachment> files})? _parked;

  /// Another conversation ([id]; `null`: a new one) is asked for: files staged for the one shown
  /// are taken out of the composer at once, before any send can carry them, and nothing is
  /// imported until Rust shows a conversation again (its push, or the one before when the
  /// request fails: [_requestFailed]).
  void _requesting(String? id) {
    if (id != null && id == _shown) return;
    if (_shown case final shown?) {
      _parked = (conversation: shown, files: _composer.attachments.value);
    }
    _composer.attachments.value = const [];
    _shown = null;
  }

  /// The request failed (`chat:<id>` refused, or no new conversation): Rust still shows the
  /// conversation before, so its files go back into the composer and attaching works again,
  /// unless another conversation was shown meanwhile.
  void _requestFailed() {
    final parked = _parked;
    _parked = null;
    if (parked == null || (_shown != null && _shown != parked.conversation)) {
      return;
    }
    _shown = parked.conversation;
    final kept = _composer.attachments.value;
    _composer.attachments.value = [
      ...parked.files,
      for (final f in kept)
        if (!parked.files.any((p) => p.vfsPath == f.vfsPath)) f,
    ].take(maxAttachments).toList();
  }

  /// Another conversation is shown: files staged for the one before are dropped (Rust refuses
  /// them in any other conversation's submission).
  void _showing(String id) {
    if (id.isEmpty || id == _shown) return;
    if (_shown != null) _composer.attachments.value = const [];
    if (_parked?.conversation != id) _parked = null;
    _shown = id;
  }

  void _resubscribeIfDetached() {
    if (_attached) return;
    setState(() {
      _generation++;
      _subscribe();
    });
  }

  /// `inbox` opens the Inbox (closing any Settings page or dialog over the shell);
  /// `chat:<id>` (an agent notification, F9: `<id>` matches [_conversationId]) opens Chat on
  /// conversation `<id>` (only a selection; an unknown one is ignored);
  /// `export:<uri>` (a save target picked before the process died, J3) opens Backup on the
  /// passphrase prompt for that target.
  void _route(String? route) {
    if (route == null || !mounted) return;
    if (route == 'inbox') {
      Navigator.of(context).popUntil((r) => r.isFirst);
      setState(() => _tab = _Tab.inbox);
    } else if (route.startsWith('chat:')) {
      final id = route.substring('chat:'.length);
      if (!_conversationId.hasMatch(id)) return;
      Navigator.of(context).popUntil((r) => r.isFirst);
      setState(() {
        _tab = _Tab.chat;
        _chatList = false;
      });
      // Rust refuses an unlisted id (`invalid`); Chat then stays on the conversation shown.
      _requesting(id);
      _gateway
          .openConversation(id)
          .then((_) {}, onError: (Object _) => _requestFailed());
    } else if (route.startsWith('export:')) {
      final target = route.substring('export:'.length);
      if (target.isEmpty) return;
      setState(() => _tab = _Tab.settings);
      Navigator.of(context).push(
        MaterialPageRoute<void>(
          builder: (_) => BackupPage(host: widget.host, resumeTarget: target),
        ),
      );
    }
  }

  void _tell(String text) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(text)));
  }

  /// Submits [text] and [files] to the conversation Rust shows. The turn may run for a long
  /// time; the conversation feed shows it. A refusal (nothing admitted) is reported here and
  /// rethrown, so the composer puts the text and files back. A run that failed after its
  /// input was admitted returns normally (nothing to send again: no duplicate) and is
  /// reported with fixed text: its reason is runtime text, shown in the feed inside an
  /// `AgentContentFrame` (Task 12's rule, as for Retry).
  Future<void> _send(String text, List<StagedAttachment> files) async {
    setState(() {
      _tab = _Tab.chat;
      _chatList = false;
    });
    final UiSubmitResult result;
    try {
      result = await _gateway.submit(
        text,
        attachments: [for (final f in files) f.vfsPath],
      );
    } catch (e) {
      _tell(sendFailure(e));
      rethrow;
    }
    if (result.status == UiSubmitStatus.failed) {
      _tell('The turn failed; see the conversation.');
    }
  }

  /// Shows a picker (Task 11's `Host.pickAttachments`), then imports each picked file into
  /// `/inbox/attachments/<conversation shown>/` and stages it in the composer. A file Rust
  /// refuses is reported and left out; the rest are staged.
  Future<void> _attach({required bool media}) async {
    final conversation = _shown;
    if (conversation == null) {
      _tell('Open a conversation first.');
      return;
    }
    final List<StagedFile> picked;
    try {
      picked = await widget.host.pickAttachments(media: media);
    } on HostError catch (e) {
      if (!e.cancelled) _tell(e.message);
      return;
    }
    for (final f in picked) {
      if (_composer.attachments.value.length >= maxAttachments) {
        _tell('At most $maxAttachments attachments per message.');
        return;
      }
      try {
        final path = await _gateway.importAttachment(
          'attachments',
          conversation,
          f.name,
          f.path,
        );
        // Another conversation was opened meanwhile: this file belongs to the one before.
        if (_shown != conversation) continue;
        _composer.attachments.value = [
          ..._composer.attachments.value,
          StagedAttachment(
            name: path.substring(path.lastIndexOf('/') + 1),
            vfsPath: path,
            mime: f.mime,
          ),
        ];
      } catch (e) {
        _tell(e is UiError ? e.message : '$e');
      }
    }
  }

  Widget _page(_Tab tab) => switch (tab) {
    _Tab.home => HomePage(gateway: _gateway, host: widget.host),
    _Tab.inbox => InboxPage(gateway: _gateway),
    _Tab.chat =>
      _status.status != 'running'
          ? _StatusPlaceholder(status: _status)
          : _chatList
          ? ConversationListPage(
              gateway: _gateway,
              onOpen: (_) => setState(() => _chatList = false),
              onRequest: _requesting,
              onRequestFailed: _requestFailed,
            )
          : ConversationPage(
              gateway: _gateway,
              onBack: () => setState(() => _chatList = true),
            ),
    _Tab.settings => SettingsPage(gateway: _gateway, host: widget.host),
  };

  /// Chat shows an open conversation (not the list or the status placeholder).
  bool get _inConversation =>
      _tab == _Tab.chat && !_chatList && _status.status == 'running';

  @override
  Widget build(BuildContext context) {
    // System and predictive Back inside a conversation returns to the list (PopScope).
    return PopScope(
      canPop: !_inConversation,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop && _inConversation) setState(() => _chatList = true);
      },
      child: _scaffold(context),
    );
  }

  Widget _scaffold(BuildContext context) {
    // The composer sends to the conversation Rust shows: not from Settings or the list.
    final composer =
        _tab != _Tab.settings &&
        !(_tab == _Tab.chat && _chatList && _status.status == 'running');
    return Scaffold(
      body: SafeArea(
        child: Column(
          children: [
            Expanded(
              child: KeyedSubtree(
                key: ValueKey(_generation),
                child: IndexedStack(
                  index: _tab.index,
                  children: [for (final t in _Tab.values) _page(t)],
                ),
              ),
            ),
            if (composer)
              Composer(state: _composer, onSend: _send, onAttach: _attach),
          ],
        ),
      ),
      bottomNavigationBar: NavigationBar(
        selectedIndex: _tab.index,
        onDestinationSelected: (i) => setState(() => _tab = _Tab.values[i]),
        destinations: [
          const NavigationDestination(
            icon: Icon(Icons.home_outlined),
            selectedIcon: Icon(Icons.home),
            label: 'Home',
          ),
          NavigationDestination(
            icon: Badge(
              isLabelVisible: _approvals > 0,
              label: Text('$_approvals'),
              child: const Icon(Icons.inbox_outlined),
            ),
            selectedIcon: Badge(
              isLabelVisible: _approvals > 0,
              label: Text('$_approvals'),
              child: const Icon(Icons.inbox),
            ),
            label: 'Inbox',
          ),
          const NavigationDestination(
            icon: Icon(Icons.chat_bubble_outline),
            selectedIcon: Icon(Icons.chat_bubble),
            label: 'Chat',
          ),
          const NavigationDestination(
            icon: Icon(Icons.settings_outlined),
            selectedIcon: Icon(Icons.settings),
            label: 'Settings',
          ),
        ],
      ),
    );
  }
}

/// Chat while the runtime is not running (spec §7.6: conversations after it starts):
/// `Starting…`, or the status and its error.
class _StatusPlaceholder extends StatelessWidget {
  const _StatusPlaceholder({required this.status});

  final UiStatus status;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Padding(
      padding: const EdgeInsets.all(16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            status.status == 'starting'
                ? 'Starting…'
                : 'PiDroid: ${status.status}',
            style: theme.textTheme.titleMedium,
          ),
          if (status.error case final error?)
            Padding(
              padding: const EdgeInsets.only(top: 8),
              child: SelectableText(
                error,
                style: TextStyle(color: theme.colorScheme.error),
              ),
            ),
        ],
      ),
    );
  }
}

/// A surface's `openUrl` (Task 15, G2): asks Rust to open [url] exactly as a2ui_core passed it
/// (`Gateway.openLink`, `device:intents.open`). On `ask` it shows the pending approval's
/// trusted [ApprovalCard] at once in a dialog on the root navigator, the card's every text
/// from Rust's pending approvals (the Inbox and the notification show it too); `denied` and
/// errors (such as no app opening the link) show in a snackbar. Never throws: a surface
/// reports nothing.
Future<void> openSurfaceLink(
  BuildContext context,
  Gateway gateway,
  Uri url,
) async {
  final messenger = ScaffoldMessenger.maybeOf(context);
  void tell(String text) =>
      messenger?.showSnackBar(SnackBar(content: Text(text)));
  final UiOpenLink result;
  try {
    result = await gateway.openLink(url.toString());
  } on UiError catch (e) {
    tell(e.message);
    return;
  } catch (e) {
    tell('$e');
    return;
  }
  if (result.status == 'denied') {
    tell('PiDroid is not allowed to open links.');
    return;
  }
  final id = result.approvalId;
  if (result.status != 'ask' || id == null || !context.mounted) return;
  await showDialog<void>(
    context: context,
    useRootNavigator: true,
    builder: (_) => _LinkApproval(gateway: gateway, id: id, tell: tell),
  );
}

/// The dialog of one pending link approval: its [ApprovalCard] while Rust lists it; it closes
/// once the approval leaves the pending list (answered here, in the Inbox or from the
/// notification).
class _LinkApproval extends StatefulWidget {
  const _LinkApproval({
    required this.gateway,
    required this.id,
    required this.tell,
  });

  final Gateway gateway;
  final String id;
  final void Function(String text) tell;

  @override
  State<_LinkApproval> createState() => _LinkApprovalState();
}

class _LinkApprovalState extends State<_LinkApproval> {
  StreamSubscription<UiInbox>? _sub;
  UiApproval? _approval;
  bool _closed = false;

  @override
  void initState() {
    super.initState();
    _sub = widget.gateway.inbox().listen((inbox) {
      final found = inbox.approvals.where((a) => a.id == widget.id).firstOrNull;
      if (found == null) {
        if (_approval != null) _close();
        return;
      }
      setState(() => _approval = found);
    }, onError: (Object _) {});
  }

  @override
  void dispose() {
    _sub?.cancel();
    super.dispose();
  }

  void _close() {
    if (_closed || !mounted) return;
    _closed = true;
    Navigator.of(context).pop();
  }

  Future<void> _answer(bool allow, UiScope scope, bool site) async {
    try {
      await widget.gateway.answerApproval(
        widget.id,
        allow: allow,
        scope: scope,
        site: site,
      );
    } on UiError catch (e) {
      // The answer is recorded; opening failed (no app for the link).
      if (e.code != 'failed') rethrow;
      widget.tell(e.message);
    }
    _close();
  }

  @override
  Widget build(BuildContext context) {
    final approval = _approval;
    return Dialog(
      child: SingleChildScrollView(
        padding: const EdgeInsets.all(8),
        child: approval == null
            ? const Padding(
                padding: EdgeInsets.all(24),
                child: Center(child: CircularProgressIndicator()),
              )
            : ApprovalCard(approval: approval, onAnswer: _answer),
      ),
    );
  }
}
