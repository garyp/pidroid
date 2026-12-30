import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import 'catalog.dart' show SurfaceServices;
import 'composer.dart';
import 'composer_drafts.dart';
import 'conversation/conversation_list_page.dart'
    show
        ConversationChoice,
        ConversationListPage,
        ConversationTitle,
        renameConversation,
        requestConversation,
        setArchived;
import 'conversation/conversation_page.dart';
import 'conversation/feed_scroll.dart';
import 'conversation/ui_slots.dart';
import 'conversation/model_picker.dart'
    show newConversationWithPick, withModelPick;
import 'gateway/gateway.dart';
import 'home/first_build_screen.dart';
import 'home/home_page.dart';
import 'host.dart';
import 'host_facts.dart';
import 'inbox/inbox_page.dart';
import 'inbox/inbox_waiting.dart';
import 'settings/backup_page.dart';
import 'settings/providers_page.dart';
import 'settings/settings_page.dart';
import 'settings/whats_new_page.dart';
import 'shell_drawer.dart';
import 'src/rust/ui/api.dart';
import 'src/rust/ui/api/types.dart';
import 'theme.dart';
import 'trusted/approval_card.dart';

/// The app: Material 3, light and dark from the system.
/// Tells the shell when a page or sheet over it closes.
final _routes = RouteObserver<ModalRoute<void>>();

class PidroidApp extends StatelessWidget {
  const PidroidApp({super.key, required this.gateway, required this.host});

  final Gateway gateway;
  final Host host;

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      navigatorObservers: [_routes],
      title: 'PiDroid',
      theme: pidroidTheme(Brightness.light),
      darkTheme: pidroidTheme(Brightness.dark),
      themeMode: ThemeMode.system,
      // The localized strings of Flutter's built-in Material library, for the selection toolbar of
      // flutter_markdown_plus, which builds on it and shows the toolbar above SafeMarkdown's bridge.
      // ignore: deprecated_member_use
      builder: (context, child) => MaterialUiCompatibilityBridge(child: child!),
      // Material, Cupertino and widget strings (the date and time pickers of a surface's
      // DateTimeInput among them) follow the device's language, for every language Material
      // ships; the app's own text stays English.
      localizationsDelegates: GlobalMaterialLocalizations.delegates,
      supportedLocales: [
        for (final l in kMaterialSupportedLanguages) Locale(l),
      ],
      // The first start builds PiDroid's JavaScript on the phone: its progress shows over the
      // shell, but only once it has taken more than a moment.
      home: FirstBuildGate(
        gateway: gateway,
        child: PidroidShell(gateway: gateway, host: host),
      ),
    );
  }
}

/// Most files staged for one message (Rust refuses more).

/// A refused submission's snackbar: Rust's message for the refusals it words for the user
/// (`invalid`, `not_running`, `limit`, `model_unavailable`), fixed text for anything else.
String sendFailure(Object e) => switch (e) {
  UiError(code: 'invalid' || 'not_running' || 'limit' || 'model_unavailable') =>
    e.message,
  _ => "Couldn't send that; try again.",
};

/// The type of a conversation's Markdown export (the host saves no other).
const markdownMime = 'text/markdown';

/// The type of a conversation's bug report.
const bugReportMime = 'application/zip';

/// What the bug report's confirmation says about the file.
String bugReportNote({required bool processRecord}) {
  final processes = processRecord
      ? ', how the app\'s processes have run (restarts, timings, memory) and '
            'your phone\'s model, system version and memory'
      : '';
  return 'This file contains the full conversation as raw data, including '
      'anything tools returned. It also says what the assistant was running '
      'when it ran out of memory or time (counts and built-in tool names, no '
      'content)$processes. Saved keys and sign-ins are blanked out, but keys '
      'that were changed or removed, or text you pasted yourself, may still '
      'appear. Share it only with people you trust.';
}

/// Now in the phone's local time as `yyyy-mm-dd hh:mm` (a Markdown export's time).
String exportedAt([DateTime? at]) {
  final t = at ?? DateTime.now();
  String two(int v) => v.toString().padLeft(2, '0');
  return '${t.year.toString().padLeft(4, '0')}-${two(t.month)}-${two(t.day)} '
      '${two(t.hour)}:${two(t.minute)}';
}

/// A conversation id in a `chat:<id>` route (as Kotlin's `Routes` accepts it).
final _conversationId = RegExp(r'^[A-Za-z0-9_-]{1,64}$');

/// A `tap:<task>:<key>:<id>` route: the task a notification signals (a decimal id), the nonce it
/// signals under (16-64 characters of `[A-Za-z0-9_-]`) and the conversation it opens.
final _tapRoute = RegExp(
  r'^tap:(\d{1,19}):([A-Za-z0-9_-]{16,64}):([A-Za-z0-9_-]{1,64})$',
);

/// The snackbar text of an extension run's message: the extension's name, then the run's text
/// (Rust cleaned and cut it). The text alone when Rust names no extension.
String runNoticeText(UiRunNotice n) =>
    n.ext.isEmpty ? n.message : '${n.ext}: ${n.message}';

/// The shell: Home, Inbox, Chat and Settings, full screen under an app bar whose hamburger
/// (with a badge counting what waits in the Inbox) opens the [ShellDrawer]; the composer under every tab but
/// Settings. On Chat, the conversation shown's extension widgets sit above and below the
/// composer, and an extension run's dialog takes the composer's place until it is answered.
class PidroidShell extends StatefulWidget {
  const PidroidShell({super.key, required this.gateway, required this.host});

  final Gateway gateway;
  final Host host;

  @override
  State<PidroidShell> createState() => _PidroidShellState();
}

class _PidroidShellState extends State<PidroidShell> with RouteAware {
  ShellTab _tab = ShellTab.home;

  /// Its state closes the drawer when a route arrives ([_route]).
  final _scaffoldKey = GlobalKey<ScaffoldState>();

  /// The drawer is open (`Scaffold.onDrawerChanged`).
  bool _drawerOpen = false;

  /// The conversations (for Chat's title and the Chats list) and the one Rust shows last
  /// (`null`: none yet).
  final _conversationList = ValueNotifier<List<UiConversationMeta>>(const []);
  List<UiConversationMeta> get _conversations => _conversationList.value;
  String? _current;

  /// Withdrawn messages are going back into the composer.
  bool _takingBack = false;
  bool _takeBackAgain = false;

  /// The conversation a send is creating, so a second send before it is shown joins it.
  Future<String>? _creating;

  /// Each conversation's composer draft: here, so they survive Settings and tab switches. The
  /// composer shows [_current]'s.
  late final _drafts = ComposerDrafts(widget.gateway);

  /// A conversation switch asked for and not yet shown by Rust: `id` is the one asked for,
  /// `null` for a new one.
  ({String? id})? _pending;

  /// How many conversations have been asked for, so that a slow search jump knows it is stale.
  int _requests = 0;

  /// The message Chat is to open at.
  final _target = ValueNotifier<FeedTarget?>(null);
  late UiStatus _status;

  /// Whether a core is attached; while not, each resume subscribes again.
  bool _attached = false;

  /// Bumped on each resubscription, so the pages subscribe again too.
  int _generation = 0;

  /// What waits in the Inbox for an answer ([inboxWaiting]).
  int _waiting = 0;
  bool _editsWaiting = false;
  StreamSubscription<UiStatus>? _statusSub;
  StreamSubscription<UiInbox>? _inboxSub;
  StreamSubscription<UiRunNotice>? _runNoticesSub;
  StreamSubscription<String>? _routeSub;
  StreamSubscription<UiConversation>? _conversationSub;
  StreamSubscription<List<UiConversationMeta>>? _conversationsSub;
  StreamSubscription<UiSlots>? _slotsSub;
  StreamSubscription<UiLive>? _liveSub;

  /// The UI slots of [_current] (`null` until Rust's first push for it), and the live state
  /// their `/app` data comes from.
  UiSlots? _slots;
  UiLive? _live;

  /// Rust's last push showed no conversation (an empty id): with no default model stored, boot
  /// creates none (spec C5), so the first send starts one ([_send]).
  bool _noneShown = false;

  /// Chat has nothing to show and no provider is usable, so it asks for one in place of the
  /// composer ([_checkProviders]).
  bool _needsProvider = false;

  int _providerChecks = 0;

  /// The tab [_checkProviders] last looked at.
  ShellTab? _checkedTab;

  late final AppLifecycleListener _lifecycle;

  Gateway get _gateway => widget.gateway;

  /// A notification tap not yet handed to the agent: sent once the core is running
  /// ([_sendPendingTap]), exactly once.
  ({String taskId, String key})? _pendingTap;

  /// Sends [_pendingTap] if the core is running. Best effort: a task that finished or never
  /// existed is no error, and a failed send is not retried.
  void _sendPendingTap() {
    final tap = _pendingTap;
    if (tap == null || _status.status != 'running') return;
    _pendingTap = null;
    unawaited(
      _gateway
          .notificationTapped(tap.taskId, tap.key)
          .then((_) {}, onError: (Object _) {}),
    );
  }

  @override
  void initState() {
    super.initState();
    _subscribe();
    _lifecycle = AppLifecycleListener(
      onResume: () {
        _resubscribeIfDetached();
        unawaited(_checkProviders());
      },
    );
    unawaited(_start());
    _routeSub = widget.host.routes().listen(_route);
  }

  /// Goes where the launch's route says; a launch with none opens What's new after an update.
  Future<void> _start() async {
    String? route;
    try {
      route = await widget.host.takeRoute();
    } catch (_) {}
    if (!mounted) return;
    if (route != null) return _route(route);
    try {
      if (!await widget.host.takeWhatsNew() || !mounted) return;
    } catch (_) {
      return;
    }
    unawaited(
      Navigator.of(context)
          .push(MaterialPageRoute<void>(builder: (_) => const WhatsNewPage())),
    );
  }

  @override
  void dispose() {
    _routes.unsubscribe(this);
    _lifecycle.dispose();
    _statusSub?.cancel();
    _inboxSub?.cancel();
    _runNoticesSub?.cancel();
    _routeSub?.cancel();
    _conversationSub?.cancel();
    _conversationsSub?.cancel();
    _slotsSub?.cancel();
    _liveSub?.cancel();
    _drafts.dispose();
    _conversationList.dispose();
    _target.dispose();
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
    _runNoticesSub?.cancel();
    _conversationSub?.cancel();
    _conversationsSub?.cancel();
    _liveSub?.cancel();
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
        _sendPendingTap();
        unawaited(_checkProviders());
      },
      onError: (Object e) {
        if (kDebugMode) debugPrint('PidroidUi status error: $e');
        setState(() {
          _status = _detached(e);
          _attached = false;
        });
      },
    );
    // Rust republishes the Inbox when a stored credential or an extension changes, so it also
    // says that a provider may have become usable.
    _inboxSub = _gateway.inbox().listen((inbox) {
      setState(() => _waiting = inboxWaiting(inbox));
      unawaited(_checkProviders());
    }, onError: (Object _) {});
    // An extension run's message (a tap on its surface, or its command): shown briefly, naming
    // the extension, whichever conversation the run ran in.
    _runNoticesSub = _gateway.runNotices().listen(
      (n) => _tell(runNoticeText(n)),
      onError: (Object _) {},
    );
    _pending = null;
    _conversationSub = _gateway.conversation().listen((c) {
      _noneShown = c.conversationId.isEmpty;
      if (c.conversationId.isNotEmpty) _show(c.conversationId);
      unawaited(_checkProviders());
    }, onError: (Object _) {});
    _conversationsSub = _gateway.conversations().listen(
      (rows) => setState(() => _conversationList.value = rows),
      onError: (Object _) {},
    );
    _liveSub = _gateway.live().listen((l) {
      setState(() => _live = l);
      if (l.waiting.any((w) => w.state == UiWaitingState.returned)) {
        unawaited(_takeBackReturned());
      }
    }, onError: (Object _) {});
    _watchSlots();
    _readEditsWaiting();
  }

  /// Whether a change to PiDroid's own code waits to be checked, for the Settings badge.
  Future<void> _readEditsWaiting() async {
    try {
      final list = await _gateway.jsGenerations();
      if (!mounted) return;
      setState(() => _editsWaiting = list.any((g) => g.waiting));
    } on UiError catch (_) {
      // The badge keeps what it last knew.
    }
  }

  /// Watches the UI slots of [_current] (none before a conversation is shown); a push for
  /// another conversation is ignored.
  void _watchSlots() {
    _slotsSub?.cancel();
    _slotsSub = null;
    _slots = null;
    final current = _current;
    if (current == null) return;
    _slotsSub = _gateway.uiSlots(current).listen((s) {
      if (s.conversationId != _current) return;
      // A dialog takes the composer's place: a keyboard left up would cover part of it.
      if (s.customInput != null && _slots?.customInput == null) {
        FocusManager.instance.primaryFocus?.unfocus();
      }
      setState(() => _slots = s);
    }, onError: (Object _) {});
  }

  /// The dialog an extension run shows in [_current], while Chat shows it.
  UiCustomInput? get _customInput =>
      _tab == ShellTab.chat ? _slots?.customInput : null;

  /// Cancels [input] (its close button, or Back on an extension's dialog): the dialog
  /// resolves with nothing. A
  /// refusal (answered meanwhile, or the run ended) is not reported: Rust's next push shows
  /// what is current.
  Future<void> _cancelCustomInput(UiCustomInput input) async {
    try {
      await _gateway.answerCustomInput(input.runId, input.n, null);
    } on UiError catch (e) {
      if (kDebugMode) debugPrint('PidroidUi custom input cancel: ${e.message}');
    }
  }

  /// Sets [_needsProvider]: whether no conversation is shown and no provider is usable. A
  /// check that fails counts as having one, so Chat keeps its composer. Only the latest
  /// check's answer is kept.
  Future<void> _checkProviders() async {
    final check = ++_providerChecks;
    var needs = false;
    if (_noneShown && _current == null && _status.status == 'running') {
      try {
        needs = !await _gateway.hasUsableProvider();
      } catch (_) {
        needs = false;
      }
    }
    if (mounted && check == _providerChecks && needs != _needsProvider) {
      setState(() => _needsProvider = needs);
    }
  }

  void _addProvider() => unawaited(
    Navigator.of(context).push(
      MaterialPageRoute<void>(
        builder: (_) => ProvidersPage(gateway: _gateway, host: widget.host),
      ),
    ),
  );

  /// A page or sheet over the shell closed: a key may have been saved there.
  @override
  void didPopNext() => unawaited(_checkProviders());

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final route = ModalRoute.of(context);
    if (route != null) _routes.subscribe(this, route);
  }

  /// Rust shows conversation [id]: the composer shows its draft, and a switch to it is done.
  void _show(String id) {
    final arrived = switch (_pending) {
      (id: null) => id != _current,
      (id: final wanted?) => id == wanted,
      null => false,
    };
    final changed = id != _current;
    if (!arrived && !changed) return;
    setState(() {
      if (arrived) _pending = null;
      if (changed) {
        // What was written before any conversation was shown belongs to the first one.
        if (_current == null) _drafts.adopt(_drafts.of(null), id);
        _current = id;
      }
    });
    if (changed) {
      _watchSlots();
      // Its feed may have arrived first, with messages to take back.
      if (_live?.waiting.any((w) => w.state == UiWaitingState.returned) ??
          false) {
        unawaited(_takeBackReturned());
      }
    }
  }

  /// Another conversation ([id]; `null`: a new one) is asked for: Send and Stop are off until
  /// Rust shows it, so neither can act on the one being left.
  void _requesting(String? id) {
    _requests++;
    _target.value = null;
    if (id != null && id == _current && _pending == null) return;
    setState(() => _pending = (id: id));
  }

  /// The request failed (`chat:<id>` refused, or no new conversation): Rust still shows the
  /// conversation before.
  void _requestFailed() => setState(() => _pending = null);

  /// Opens the full-screen conversation list and shows what the user picks there. With no
  /// conversation to list, goes to Chat, where the first message starts one.
  Future<void> _showChats() async {
    if (_conversations.isEmpty) {
      setState(() => _tab = ShellTab.chat);
      return;
    }
    final choice = await Navigator.of(context).push(
      MaterialPageRoute<ConversationChoice>(
        builder: (_) => ConversationListPage(
          gateway: _gateway,
          conversations: _conversationList,
          shownId: _current,
        ),
      ),
    );
    if (choice == null || !mounted) return;
    // Opening at a match is for reading. Closing the list gives the composer its focus back,
    // and with it the keyboard: the shell takes the focus instead.
    if (choice.entryId != null) FocusScope.of(context).requestScopeFocus();
    final id = choice.id;
    await requestConversation(
      ScaffoldMessenger.maybeOf(context),
      id,
      id == null
          ? () => newConversationWithPick(context, _gateway, host: widget.host)
          : () async {
              await _gateway.openConversation(id);
              return id;
            },
      onRequest: _requesting,
      onRequestFailed: _requestFailed,
      onOpen: (shown) {
        if (!mounted) return;
        setState(() => _tab = ShellTab.chat);
        if (choice.entryId case final entry?) {
          unawaited(_openAt(shown, entry));
        }
      },
    );
  }

  /// Has Chat show conversation [id] at message [entryId], unless another has been asked for
  /// by the time Rust holds the message.
  Future<void> _openAt(String id, String entryId) async {
    final request = _requests;
    var held = false;
    try {
      held = await _gateway.showEntry(id, entryId);
    } catch (_) {}
    if (!mounted || request != _requests) return;
    if (held) {
      _target.value = (conversationId: id, entryId: entryId);
    } else {
      _tell(jumpFailed);
    }
  }

  void _resubscribeIfDetached() {
    if (_attached) return;
    setState(() {
      _generation++;
      _subscribe();
    });
  }

  /// `inbox` opens the Inbox (closing any Settings page or dialog over the shell, and the
  /// drawer: a local-history entry of the first route, which `popUntil` leaves open);
  /// `chat:<id>` (an agent notification, F9: `<id>` matches [_conversationId]) opens Chat on
  /// conversation `<id>` (only a selection; an unknown one is ignored);
  /// `tap:<task>:<key>:<id>` (an agent notification that signals a task, [_tapRoute]) opens Chat on
  /// conversation `<id>` as `chat:<id>` does, and tells the agent the notification was tapped;
  /// `export:<uri>` (a save target picked before the process died, J3) opens Backup on the
  /// passphrase prompt for that target.
  void _route(String? route) {
    if (route == null || !mounted) return;
    final tap = _tapRoute.firstMatch(route);
    if (tap != null) {
      // The conversation opens at once; the tap waits for a running core (a cold start from the
      // notification arrives while it is still starting).
      _pendingTap = (taskId: tap.group(1)!, key: tap.group(2)!);
      _sendPendingTap();
      _route('chat:${tap.group(3)}');
      return;
    }
    if (route == 'inbox') {
      _closeAll();
      setState(() => _tab = ShellTab.inbox);
    } else if (route.startsWith('chat:')) {
      final id = route.substring('chat:'.length);
      if (!_conversationId.hasMatch(id)) return;
      _closeAll();
      setState(() => _tab = ShellTab.chat);
      // Rust refuses an unlisted id (`invalid`); Chat then stays on the conversation shown.
      _requesting(id);
      _gateway
          .openConversation(id)
          .then((_) {}, onError: (Object _) => _requestFailed());
    } else if (route.startsWith('export:')) {
      final target = route.substring('export:'.length);
      if (target.isEmpty) return;
      setState(() => _tab = ShellTab.settings);
      Navigator.of(context).push(
        MaterialPageRoute<void>(
          builder: (_) => BackupPage(
            gateway: widget.gateway,
            host: widget.host,
            resumeTarget: target,
          ),
        ),
      );
    }
  }

  /// Closes every page, sheet and dialog over the shell, and its drawer.
  void _closeAll() {
    Navigator.of(context).popUntil((r) => r.isFirst);
    _scaffoldKey.currentState?.closeDrawer();
  }

  void _tell(String text) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(text)));
  }

  /// Submits [text], [files], [skill] and [template] (chosen in the composer) to the
  /// conversation shown when Send was tapped, whatever is shown by the time Rust runs it. The
  /// turn may run for a long time; the conversation feed shows it. A refusal (nothing admitted)
  /// is reported here and rethrown, so the composer puts the text and files back. A run that
  /// failed after its input was admitted returns normally (nothing to send again: no duplicate)
  /// and is reported with fixed text: its reason is runtime text, shown in the feed inside an
  /// `AgentContentFrame` (as for Retry). A model pi-ai no longer lists asks for another for
  /// that conversation first, then sends again ([withModelPick]). With no conversation shown at
  /// all (first run, spec C5), the send starts one first, through the required picker when no
  /// default is stored ([newConversationWithPick]), and goes to it.
  Future<void> _send(
    String text,
    List<StagedAttachment> files,
    String? skill,
    String? template,
  ) async {
    // Read before anything is awaited: the draft and conversation on screen at the tap.
    var conversation = _current;
    final draft = _drafts.of(conversation);
    final stops = draft.stops;
    setState(() => _tab = ShellTab.chat);
    Future<UiSubmitResult> submit() => _gateway.submit(
      text,
      // Rust refuses an empty id: nothing is shown yet.
      conversationId: conversation ?? '',
      attachments: [for (final f in files) f.vfsPath],
      skill: skill,
      template: template,
    );
    final UiSubmitResult result;
    try {
      if (conversation == null && _noneShown) {
        final created = await (_creating ??= newConversationWithPick(
          context,
          _gateway,
          host: widget.host,
        ).whenComplete(() => _creating = null));
        conversation = created;
        _drafts.adopt(draft, created);
        if (!mounted) return;
        if (_current == null) _show(created);
      }
      final target = conversation;
      result = target == null
          ? await submit()
          : await withModelPick(
              context,
              _gateway,
              submit,
              conversationId: target,
              host: widget.host,
            );
    } catch (e) {
      // A throw means nothing was stored, so the composer puts the message back. After Stop it
      // reads `Stopped.`, not as a failure.
      _tell(draft.stops != stops ? 'Stopped.' : sendFailure(e));
      rethrow;
    }
    // `stopped` (Stop) is no failure: the conversation shows `Stopped.`. Nor is `parked`, which
    // a send whose runtime restarted during its turn returns too: the turn is recovered and runs on.
    if (result.status == UiSubmitStatus.failed && draft.stops == stops) {
      _tell('The turn failed; see the conversation.');
    }
  }

  /// A command chosen in the composer's `/` sheet: runs it in the conversation shown, with
  /// [args] the composer's text, and shows Chat, where its row appears. With no conversation
  /// shown there is nowhere to run it; a refusal is told and rethrown, so the composer keeps
  /// the text.
  Future<void> _runCommand(String id, String args) async {
    final current = _current;
    if (current == null) {
      _tell('Open a conversation to run a command in.');
      throw StateError('no conversation');
    }
    setState(() => _tab = ShellTab.chat);
    try {
      await _gateway.runCommand(current, id, args);
    } on UiError catch (e) {
      _tell(e.message);
      rethrow;
    } catch (_) {
      _tell("Couldn't run the command; try again.");
      rethrow;
    }
  }

  /// **Stop** in the composer or a run's dialog: asks Rust to end the work of the conversation
  /// shown, and no other; a send running there then completes. A refusal is reported, and the
  /// send is no longer treated as stopped: a real failure later shows its error and puts the
  /// text back.
  Future<void> _stop() async {
    final conversation = _current;
    if (conversation == null || _pending != null) return;
    final draft = _drafts.of(conversation);
    draft.stops++;
    try {
      await _gateway.stopTurn(conversationId: conversation);
    } catch (e) {
      draft.stops--;
      _tell(switch (e) {
        UiError(code: 'not_running') => e.message,
        _ => "Couldn't stop the reply; try again.",
      });
    }
  }

  /// Messages withdrawn from the conversation shown (Stop, Take back, a killed app) go back into its composer.
  /// The feed says there are some; Rust says which ones the draft does not hold yet.
  Future<void> _takeBackReturned() async {
    final conversation = _current;
    if (conversation == null) return;
    // Asked for while one is under way (another withdrawal, another conversation): look again after it.
    if (_takingBack) {
      _takeBackAgain = true;
      return;
    }
    _takingBack = true;
    try {
      final sends = await _gateway.returnedSends(conversation);
      if (mounted && sends.isNotEmpty) {
        await _drafts.putBack(conversation, sends);
      }
    } catch (e) {
      // The feed still carries them: its next push tries again.
      if (kDebugMode) debugPrint('PidroidUi take back: $e');
    } finally {
      _takingBack = false;
    }
    if (_takeBackAgain && mounted) {
      _takeBackAgain = false;
      await _takeBackReturned();
    }
  }

  /// Shows a picker (`Host.pickAttachments`), then imports each picked file into
  /// `/inbox/attachments/<conversation shown>/` and stages it in that conversation's draft, also
  /// if another is shown by then. The files that could not be copied or imported are listed with
  /// their reasons; the rest are staged, all in one change to the draft.
  Future<void> _attach({required bool media}) async {
    final conversation = _pending == null ? _current : null;
    if (conversation == null) {
      _tell('Open a conversation first.');
      return;
    }
    final draft = _drafts.of(conversation);
    final failed = <(String, String)>[];
    final added = <StagedAttachment>[];
    draft.adding.value++;
    try {
      final picked = await widget.host.pickAttachments(media: media);
      for (final f in picked) {
        if (f.error case final error?) {
          failed.add((f.name, error));
          continue;
        }
        try {
          final path = await _gateway.importAttachment(
            'attachments',
            conversation,
            f.name,
            f.path,
          );
          added.add(
            StagedAttachment(
              name: path.substring(path.lastIndexOf('/') + 1),
              vfsPath: path,
              mime: f.mime,
            ),
          );
        } catch (e) {
          failed.add((f.name, e is UiError ? e.message : '$e'));
        }
      }
    } on HostError catch (e) {
      if (!e.cancelled) _tell(e.message);
    } finally {
      // The drafts go with the shell.
      if (mounted) {
        if (added.isNotEmpty) {
          draft.attachments.value = [...draft.attachments.value, ...added];
        }
        draft.adding.value--;
      }
    }
    if (failed.isNotEmpty) await _showNotAttached(failed);
  }

  /// Names each file that was not attached, and why.
  Future<void> _showNotAttached(List<(String, String)> failed) async {
    if (!mounted) return;
    await showDialog<void>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Some files were not attached'),
        scrollable: true,
        content: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            for (final (name, reason) in failed)
              Padding(
                padding: const EdgeInsets.only(bottom: 8),
                child: Text('${_shownName(name)}: $reason'),
              ),
          ],
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(),
            child: const Text('OK'),
          ),
        ],
      ),
    );
  }

  /// A provider's display name as a line of PiDroid's own dialog: without the characters that
  /// break or reorder a line.
  static String _shownName(String name) {
    final shown = name.replaceAll(_unprintable, '');
    return shown.isEmpty ? 'A file' : shown;
  }

  static final _unprintable = RegExp(
    r'[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]',
    unicode: true,
  );

  /// The conversation menu's Save as Markdown…: Rust exports the conversation shown
  /// and stages the file; the system save picker (suggesting its name) picks where it goes,
  /// then the host copies it there. Cancelling the picker does nothing.
  Future<void> _saveMarkdown(String conversation) async {
    try {
      final file = await _gateway.exportMarkdown(conversation, exportedAt());
      final target = await widget.host.pickSaveTarget(markdownMime, file.name);
      if (target == null) return;
      await widget.host.copyToTarget(target, file.path);
      _tell('Saved ${file.name}');
    } catch (e) {
      _exportFailed(e);
    }
  }

  /// The conversation menu's Share as Markdown: Rust exports the conversation shown
  /// and stages the file; the host shows the share chooser for it.
  Future<void> _shareMarkdown(String conversation) async {
    try {
      final file = await _gateway.exportMarkdown(conversation, exportedAt());
      await widget.host.shareFile(file.path, markdownMime);
    } catch (e) {
      _exportFailed(e);
    }
  }

  /// The conversation menu's Export for a bug report: after the user confirms what the file
  /// holds, Rust builds the `.zip` of the conversation's stored rows and the host shows the
  /// share chooser for it, its subject `PiDroid bug report: <title>`.
  Future<void> _shareBugReport(String conversation) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Export for a bug report'),
        content: Text(
          bugReportNote(processRecord: _gateway.trustedProcessEnabled()),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(false),
            child: const Text('Cancel'),
          ),
          TextButton(
            onPressed: () => Navigator.of(context).pop(true),
            child: const Text('Export'),
          ),
        ],
      ),
    );
    if (ok != true || !mounted) return;
    try {
      final facts = await hostFacts(widget.host);
      final file = await _gateway.exportBugReport(
        conversation,
        exportedAt(),
        versionName: facts.versionName,
        versionCode: facts.versionCode,
        platform: facts.platform,
      );
      // The subject is Rust's, built from the title with saved keys redacted.
      await widget.host.shareFile(
        file.path,
        bugReportMime,
        subject: file.subject,
      );
    } catch (e) {
      _exportFailed(e);
    }
  }

  /// A failed export's snackbar: a [UiError] as [sendFailure] words it (Rust's own texts
  /// shown, a runtime error's never), a host error's message unless the user cancelled.
  void _exportFailed(Object e) => switch (e) {
    UiError() => _tell(sendFailure(e)),
    HostError(cancelled: true) => null,
    HostError(:final message) => _tell(message),
    _ => _tell('$e'),
  };

  /// The title of the conversation [id], as the list last reported it (empty if it has none).
  String _titleOf(String id) =>
      _conversations.where((m) => m.id == id).firstOrNull?.title ?? '';

  Future<void> _rename(String id) =>
      renameConversation(context, _gateway, id: id, title: _titleOf(id));

  bool _isArchived(String id) =>
      _conversations.any((m) => m.id == id && m.archived);

  /// Archives conversation [id] from the menu. Archiving puts a chat away, so the composer
  /// does not get its focus, and with it the keyboard, back: the shell takes the focus instead.
  void _archive(String id) {
    FocusScope.of(context).requestScopeFocus();
    unawaited(setArchived(context, _gateway, id, archived: true));
  }

  /// The app bar's conversation menu while Chat shows a conversation: Rename, Archive or
  /// Unarchive, Share and Save as Markdown, or a disabled `Starting…` while the runtime is not running.
  List<Widget>? _actions() {
    final current = _current;
    if (_tab != ShellTab.chat || current == null) return null;
    final running = _status.status == 'running';
    final archived = _isArchived(current);
    return [
      PopupMenuButton<String>(
        tooltip: 'Conversation options',
        onSelected: (item) => switch (item) {
          'rename' => _rename(current),
          'archive' => _archive(current),
          'unarchive' => unawaited(
            setArchived(context, _gateway, current, archived: false),
          ),
          'share' => _shareMarkdown(current),
          'save' => _saveMarkdown(current),
          'bug' => _shareBugReport(current),
          _ => null,
        },
        itemBuilder: (_) => running
            ? [
                const PopupMenuItem(value: 'rename', child: Text('Rename')),
                // The value holds what the label says: the list may change under the
                // open menu.
                PopupMenuItem(
                  value: archived ? 'unarchive' : 'archive',
                  child: Text(archived ? 'Unarchive' : 'Archive'),
                ),
                const PopupMenuItem(
                  value: 'share',
                  child: Text('Share as Markdown'),
                ),
                const PopupMenuItem(
                  value: 'save',
                  child: Text('Save as Markdown…'),
                ),
                const PopupMenuItem(
                  value: 'bug',
                  child: Text('Export for a bug report'),
                ),
              ]
            : const [PopupMenuItem(enabled: false, child: Text('Starting…'))],
      ),
    ];
  }

  Widget _page(ShellTab tab) => switch (tab) {
    ShellTab.home => HomePage(gateway: _gateway, host: widget.host),
    ShellTab.inbox => InboxPage(
      gateway: _gateway,
      host: widget.host,
      onOpenConversation: (id) => _route('chat:$id'),
      openUrl: _openSurfaceLink,
    ),
    ShellTab.chat =>
      _status.status != 'running'
          ? _StatusPlaceholder(status: _status)
          : _needsProvider && _current == null
          ? _NoProvider(onAdd: _addProvider)
          : ConversationPage(
              gateway: _gateway,
              host: widget.host,
              liveRuns: _slots?.liveRuns ?? const [],
              target: _target,
            ),
    ShellTab.settings => SettingsPage(
      gateway: _gateway,
      host: widget.host,
      running: _status.status == 'running',
      shown: _tab == ShellTab.settings,
    ),
  };

  /// The app bar's title: the tab's name; on Chat, the conversation's title, which is
  /// runtime-reported: a [ConversationTitle] (F14), `Untitled` when empty. Tapping it renames
  /// the conversation.
  Widget _title() {
    final current = _current;
    if (_tab != ShellTab.chat || current == null) {
      return Text(switch (_tab) {
        ShellTab.home => 'Home',
        ShellTab.inbox => 'Inbox',
        ShellTab.chat => 'Chat',
        ShellTab.settings => 'Settings',
      });
    }
    final title = _titleOf(current);
    final text = title.isEmpty
        ? const Text('Untitled')
        : ConversationTitle(title);
    // Rust refuses a rename while the runtime is not running.
    if (_status.status != 'running') return text;
    return Semantics(
      button: true,
      child: Tooltip(
        message: 'Rename conversation',
        child: InkWell(
          onTap: () => unawaited(_rename(current)),
          child: ConstrainedBox(
            constraints: const BoxConstraints(minWidth: 48, minHeight: 48),
            child: Align(
              alignment: AlignmentDirectional.centerStart,
              widthFactor: 1,
              heightFactor: 1,
              child: text,
            ),
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    // System and predictive Back: an open drawer closes first, then another tab returns to
    // Home, and Home leaves the app. A PopScope that cannot pop vetoes the route's pop before
    // its local history (the drawer's entry) is asked (`ModalRoute.popDisposition`), so it
    // can pop while the drawer is open.
    // A run's dialog on Chat takes Back first: it is cancelled, and Chat stays. A tool's
    // question does not: Back leaves it waiting, and only its close button dismisses it.
    final shown = _customInput;
    final custom = shown?.fromTool ?? true ? null : shown;
    return PopScope(
      canPop: _tab == ShellTab.home || _drawerOpen,
      onPopInvokedWithResult: (didPop, _) {
        if (didPop) return;
        if (custom != null) {
          unawaited(_cancelCustomInput(custom));
        } else {
          setState(() => _tab = ShellTab.home);
        }
      },
      child: _scaffold(context),
    );
  }

  /// Extension UI around the composer, in [SurfaceServices]: only on Chat, for the
  /// conversation shown.
  Widget _slotUi(Widget Function(String conversation, UiSlots slots) build) {
    final current = _current;
    final slots = _slots;
    if (_tab != ShellTab.chat || current == null || slots == null) {
      return const SizedBox.shrink();
    }
    return SurfaceServices(
      gateway: _gateway,
      host: widget.host,
      openUrl: _openSurfaceLink,
      child: build(current, slots),
    );
  }

  /// The extension widgets above or below the composer.
  Widget _slotStack({required bool above}) => _slotUi(
    (current, slots) => UiSlotStack(
      surfaces: above ? slots.aboveComposer : slots.belowComposer,
      conversationId: current,
      live: _live,
    ),
  );

  /// A surface's `openUrl` ([openSurfaceLink]); one tear-off, so the surfaces keep their
  /// catalogs across rebuilds.
  Future<void> _openSurfaceLink(Uri url) =>
      openSurfaceLink(context, _gateway, widget.host, url);

  Widget _scaffold(BuildContext context) {
    // A provider may have been added on another tab (Settings).
    if (_tab != _checkedTab) {
      _checkedTab = _tab;
      if (_tab == ShellTab.chat) {
        scheduleMicrotask(() => unawaited(_checkProviders()));
      }
    }
    return Scaffold(
      key: _scaffoldKey,
      onDrawerChanged: (open) {
        setState(() => _drawerOpen = open);
        // The user may have chosen a version since the last read.
        if (open) _readEditsWaiting();
      },
      appBar: AppBar(
        leading: _MenuButton(waiting: _waiting),
        title: _title(),
        actions: _actions(),
      ),
      drawer: ShellDrawer(
        gateway: _gateway,
        host: widget.host,
        selected: _tab,
        waiting: _waiting,
        editsWaiting: _editsWaiting,
        shownId: _current,
        onDestination: (tab) => setState(() => _tab = tab),
        onChats: () => unawaited(_showChats()),
        onOpen: (_) => setState(() => _tab = ShellTab.chat),
        onRequest: _requesting,
        onRequestFailed: _requestFailed,
      ),
      body: SafeArea(
        // The body's height follows the keyboard: a run's dialog takes its share of it.
        child: LayoutBuilder(
          builder: (context, box) => Column(
            children: [
              Expanded(
                child: KeyedSubtree(
                  key: ValueKey(_generation),
                  child: IndexedStack(
                    index: _tab.index,
                    children: [for (final t in ShellTab.values) _page(t)],
                  ),
                ),
              ),
              _slotStack(above: true),
              if (_current case final current?
                  when _tab == ShellTab.chat &&
                      _customInput == null &&
                      _isArchived(current))
                _ArchivedLine(
                  onUnarchive: _status.status == 'running' && _pending == null
                      ? () => unawaited(
                          setArchived(
                            context,
                            _gateway,
                            current,
                            archived: false,
                          ),
                        )
                      : null,
                ),
              // A run's dialog takes the composer's place on Chat until it is answered.
              if (_customInput case final custom?)
                _slotUi(
                  (current, _) => UiCustomInputView(
                    key: ValueKey('${custom.runId}/${custom.n}'),
                    input: custom,
                    conversationId: current,
                    live: _live,
                    onCancel: () => unawaited(_cancelCustomInput(custom)),
                    onStop: () => unawaited(_stop()),
                    room: box.maxHeight,
                  ),
                )
              // The composer sends to the conversation Rust shows: not from Settings.
              else if (_tab != ShellTab.settings &&
                  !(_tab == ShellTab.chat &&
                      _needsProvider &&
                      _current == null))
                Composer(
                  state: _drafts.of(_current),
                  onSend: _send,
                  onStop: _stop,
                  busy:
                      (_live?.busy ?? false) ||
                      (_tab == ShellTab.chat &&
                          (_slots?.liveRuns.isNotEmpty ?? false)),
                  enabled: _pending == null,
                  modelTakesImages: _live?.agent?.images != false,
                  onAttach: _attach,
                  skills: _gateway.skills,
                  templates: _gateway.promptTemplates,
                  commands: _gateway.commands,
                  onCommand: _runCommand,
                ),
              _slotStack(above: false),
            ],
          ),
        ),
      ),
    );
  }
}

/// The line above the composer of an archived conversation; [onUnarchive] is `null` while it
/// cannot be unarchived.
class _ArchivedLine extends StatelessWidget {
  const _ArchivedLine({required this.onUnarchive});

  final VoidCallback? onUnarchive;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.fromLTRB(16, 0, 8, 0),
    child: Row(
      children: [
        const Icon(Icons.archive_outlined, size: 20),
        const SizedBox(width: 12),
        const Expanded(child: Text('This conversation is archived.')),
        TextButton(onPressed: onUnarchive, child: const Text('Unarchive')),
      ],
    ),
  );
}

/// Chat with no conversation and no usable provider: what is missing, and where to add it.
class _NoProvider extends StatelessWidget {
  const _NoProvider({required this.onAdd});

  final VoidCallback onAdd;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.all(16),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          'Add a model provider to start chatting.',
          style: Theme.of(context).textTheme.titleMedium,
        ),
        const SizedBox(height: 16),
        FilledButton(onPressed: onAdd, child: const Text('Add a provider')),
      ],
    ),
  );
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

/// A surface's `openUrl`: asks Rust to open [url] exactly as a2ui_core passed it
/// (`Gateway.openLink`, `device:intents.open`). On `ask` it shows the pending approval's
/// trusted [ApprovalCard] at once in a dialog on the root navigator, the card's every text
/// from Rust's pending approvals (the Inbox and the notification show it too); `denied` and
/// errors (such as no app opening the link) show in a snackbar. Never throws: a surface
/// reports nothing.
Future<void> openSurfaceLink(
  BuildContext context,
  Gateway gateway,
  Host host,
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
    builder: (_) =>
        _LinkApproval(gateway: gateway, host: host, id: id, tell: tell),
  );
}

/// The dialog of one pending link approval: its [ApprovalCard] while Rust lists it; it closes
/// once the approval leaves the pending list (answered here, in the Inbox or from the
/// notification).
class _LinkApproval extends StatefulWidget {
  const _LinkApproval({
    required this.gateway,
    required this.host,
    required this.id,
    required this.tell,
  });

  final Gateway gateway;
  final Host host;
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
      final found = inbox.asks
          .map((ask) => ask.approval)
          .where((a) => a?.id == widget.id)
          .firstOrNull;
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
    // This dialog's own route: a page opened from the card may be above it.
    Navigator.of(context).removeRoute(ModalRoute.of(context)!);
  }

  Future<void> _answer(bool allow, UiScope scope, UiReach reach) async {
    try {
      await widget.gateway.answerApproval(
        widget.id,
        allow: allow,
        scope: scope,
        reach: reach,
      );
    } on UiError catch (e) {
      // The answer is recorded; opening failed (no app for the link).
      if (e.code != 'failed') rethrow;
      widget.tell(e.message);
    }
    _close();
  }

  Future<void> _pick(UiScope scope, List<String> ids) async {
    await widget.gateway.answerPickedApproval(
      widget.id,
      scope: scope,
      ids: ids,
    );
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
            : ApprovalCard(
                approval: approval,
                host: widget.host,
                onAnswer: _answer,
                onPick: _pick,
                onText: (field, offset) =>
                    widget.gateway.approvalText(widget.id, field, offset),
              ),
      ),
    );
  }
}

/// The app bar's menu button, with a badge counting what waits in the Inbox.
class _MenuButton extends StatelessWidget {
  const _MenuButton({required this.waiting});

  final int waiting;

  @override
  Widget build(BuildContext context) {
    // The app bar centres only a button that is its direct leading widget, and a badge passes
    // loose constraints on: without this the button sits in the slot's top corner, with the
    // badge above the bar, where it is clipped.
    return Center(
      child: InboxCountBadge(
        count: waiting,
        // Low enough to stay inside the bar at the largest label, and right of most of the
        // icon.
        offset: Offset.zero,
        child: const DrawerButton(),
      ),
    );
  }
}
