import 'dart:async';

// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api/types.dart';
import '../trusted/arming.dart';
import '../trusted/shield.dart';
import 'settings_page.dart' show errorText;

/// Whether [phase] is the end of a sign-in.
bool isTerminal(UiSignInPhase phase) => switch (phase) {
  UiSignInPhase.done ||
  UiSignInPhase.failed ||
  UiSignInPhase.cancelled ||
  UiSignInPhase.timedOut => true,
  UiSignInPhase.waiting || UiSignInPhase.exchanging => false,
};

/// Watches sign-in [id] from now on, for one listener that may come later: states that arrive
/// before it listens are kept for it. Rust refuses to watch a sign-in that has ended, so the
/// caller subscribes right after the start, before opening the browser (final review M1).
/// A caller that ends up not listening cancels it with `listen(null).cancel()`.
Stream<UiSignInState> watchSignInNow(Gateway gateway, String id) {
  final out = StreamController<UiSignInState>();
  final sub = gateway
      .watchSignIn(id)
      .listen(out.add, onError: out.addError, onDone: out.close);
  // Not awaited: a listener's cancel (e.g. `firstWhere`'s) does not wait on the source's.
  out.onCancel = () => unawaited(sub.cancel());
  return out.stream;
}

/// The waiting sheet for a started sign-in [signIn] (Copy, "Waiting sheet"): the
/// line "Waiting for (provider) in your browser…", a progress indicator and **Cancel** ([Gateway.cancelSignIn]).
/// After [pasteAfter], `Browser didn't come back?` opens the field `Paste the address from the
/// browser` with **Continue** ([Gateway.finishSignIn]); a refusal shows under the field.
///
/// The sheet listens to [states] (from [watchSignInNow]); on a terminal state it calls [Host.endSignIn]
/// and pops with that state (its message is Rust's: the caller shows it). It is closed only by
/// its own buttons or a terminal state; Back cancels the sign-in. Closing it in any way ends
/// the host's foreground service.
Future<UiSignInState?> showSignInSheet(
  BuildContext context, {
  required Gateway gateway,
  required Host host,
  required UiSignIn signIn,
  required Stream<UiSignInState> states,
  Duration pasteAfter = const Duration(seconds: 20),
}) => showModalBottomSheet<UiSignInState>(
  context: context,
  isScrollControlled: true,
  useSafeArea: true,
  isDismissible: false,
  enableDrag: false,
  builder: (context) => Padding(
    padding: EdgeInsets.only(bottom: MediaQuery.viewInsetsOf(context).bottom),
    child: _SignInSheet(
      gateway: gateway,
      host: host,
      signIn: signIn,
      states: states,
      pasteAfter: pasteAfter,
    ),
  ),
);

class _SignInSheet extends StatefulWidget {
  const _SignInSheet({
    required this.gateway,
    required this.host,
    required this.signIn,
    required this.states,
    required this.pasteAfter,
  });

  final Gateway gateway;
  final Host host;
  final UiSignIn signIn;
  final Stream<UiSignInState> states;
  final Duration pasteAfter;

  @override
  State<_SignInSheet> createState() => _SignInSheetState();
}

class _SignInSheetState extends State<_SignInSheet> {
  final _field = TextEditingController();
  StreamSubscription<UiSignInState>? _sub;
  Timer? _timer;
  bool _canPaste = false;
  bool _pasting = false;
  bool _busy = false;
  bool _closed = false;
  String? _error;

  @override
  void initState() {
    super.initState();
    _sub = widget.states.listen(
      (s) {
        if (isTerminal(s.phase)) _close(s);
      },
      onError: (Object e) => _close(
        UiSignInState(phase: UiSignInPhase.failed, message: errorText(e)),
      ),
    );
    _timer = Timer(widget.pasteAfter, () {
      if (mounted) setState(() => _canPaste = true);
    });
  }

  @override
  void dispose() {
    _sub?.cancel();
    _timer?.cancel();
    _field.dispose();
    _endHost();
    super.dispose();
  }

  void _endHost() {
    unawaited(widget.host.endSignIn().catchError((Object _) {}));
  }

  /// Ends the host's service and pops with [state].
  void _close(UiSignInState state) {
    if (_closed || !mounted) return;
    _closed = true;
    _endHost();
    Navigator.of(context).pop(state);
  }

  void _cancel() => widget.gateway.cancelSignIn(widget.signIn.id);

  Future<void> _continue() async {
    final text = _field.text.trim();
    if (_busy || text.isEmpty) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await widget.gateway.finishSignIn(widget.signIn.id, text);
    } catch (e) {
      if (mounted) setState(() => _error = errorText(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    return PopScope(
      canPop: false,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop) _cancel();
      },
      child: SingleChildScrollView(
        padding: const EdgeInsets.all(16),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(
              'Waiting for ${widget.signIn.providerName} in your browser…',
              style: Theme.of(context).textTheme.titleMedium,
            ),
            const SizedBox(height: 16),
            const LinearProgressIndicator(),
            const SizedBox(height: 16),
            if (_canPaste && !_pasting)
              Align(
                alignment: AlignmentDirectional.centerStart,
                child: TextButton(
                  onPressed: () => setState(() => _pasting = true),
                  child: const Text("Browser didn't come back?"),
                ),
              ),
            if (_pasting) ...[
              TextField(
                controller: _field,
                autocorrect: false,
                enableSuggestions: false,
                keyboardType: TextInputType.url,
                decoration: InputDecoration(
                  labelText: 'Paste the address from the browser',
                  errorText: _error,
                  errorMaxLines: 3,
                  border: const OutlineInputBorder(),
                ),
                onSubmitted: (_) => _continue(),
              ),
              const SizedBox(height: 8),
              Align(
                alignment: AlignmentDirectional.centerEnd,
                child: FilledButton(
                  onPressed: _busy ? null : _continue,
                  child: const Text('Continue'),
                ),
              ),
            ],
            Align(
              alignment: AlignmentDirectional.centerEnd,
              child: TextButton(
                onPressed: _cancel,
                child: const Text('Cancel'),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// Signs in to MCP server [server] (Settings' `Sign in` and `Sign in again`, the Inbox notice's
/// `Sign in`; design "UI touchpoints", P8, P12):
///
/// 1. `Finding <server>'s sign-in page…` while Rust finds the sign-in service, with **Cancel**
///    ([Gateway.cancelMcpSignInStart]);
/// 2. the confirm sheet, `Sign in to <server> at <host>?` with the host Rust read from the
///    authorize URL: **Continue** opens the browser, **Cancel** (or Back) ends the session
///    ([Gateway.cancelSignIn]);
/// 3. 2h's waiting sheet ([showSignInSheet]) with `<server>` as the provider name.
///
/// The outcome is a snackbar with Rust's text (`Signed in to <server>.`, `Sign-in cancelled.`,
/// `Sign-in failed: <reason>`). The sheets go on the navigator of [context], not on [context]
/// itself: the Inbox notice that starts a sign-in leaves the list once the server is signed in.
Future<void> startMcpSignIn(
  BuildContext context,
  Gateway gateway,
  Host host,
  String server,
) async {
  final messenger = ScaffoldMessenger.maybeOf(context);
  void tell(String? text) {
    if (text != null) messenger?.showSnackBar(SnackBar(content: Text(text)));
  }

  // The sheets' context: `Navigator.of` on a navigator's own context is that navigator.
  final stage = Navigator.of(context).context;
  final start = gateway.startMcpSignIn(server);
  final found = await showModalBottomSheet<_Found>(
    context: stage,
    isScrollControlled: true,
    useSafeArea: true,
    isDismissible: false,
    enableDrag: false,
    builder: (_) => _FindingSheet(
      server: server,
      start: start,
      onCancel: gateway.cancelMcpSignInStart,
    ),
  );
  if (found == null) {
    // The sheet went without an outcome (its navigator is gone): end what the start begins.
    unawaited(
      start.then((s) => gateway.cancelSignIn(s.id), onError: (Object _) {}),
    );
    return;
  }
  final s = found.signIn;
  if (s == null) {
    tell(errorText(found.error!));
    return;
  }
  if (found.cancelled) {
    // Cancel was tapped, but the start had already made its session: end it.
    gateway.cancelSignIn(s.id);
    tell('Sign-in cancelled.');
    return;
  }
  // The confirm sheet names the host Rust read from the authorize URL (D8, normalized as
  // approval cards show hosts). Without it the user cannot tell where the browser goes:
  // fail closed.
  final authHost = s.authHost;
  if (authHost == null || authHost.isEmpty) {
    gateway.cancelSignIn(s.id);
    tell(noAuthHost);
    return;
  }
  // Watch before the browser opens: Rust refuses an ended sign-in (M1). The states are
  // relayed to the waiting sheet; a terminal one that comes first (the session timed out while
  // the user looked) closes the confirm sheet, and its message is the outcome (final review M6).
  final relay = StreamController<UiSignInState>();
  final ended = Completer<UiSignInState>();
  void end(UiSignInState state) {
    if (!ended.isCompleted) ended.complete(state);
  }

  final watch = watchSignInNow(gateway, s.id).listen(
    (state) {
      if (isTerminal(state.phase)) end(state);
      relay.add(state);
    },
    onError: (Object e) {
      end(UiSignInState(phase: UiSignInPhase.failed, message: errorText(e)));
      relay.addError(e);
    },
    onDone: relay.close,
  );
  relay.onCancel = () => unawaited(watch.cancel());
  final states = relay.stream;
  void drop() => unawaited(states.listen(null).cancel());
  final go = stage.mounted
      ? await showModalBottomSheet<bool>(
          context: stage,
          isScrollControlled: true,
          useSafeArea: true,
          isDismissible: false,
          enableDrag: false,
          builder: (_) => _ConfirmSheet(
            host: host,
            signIn: s,
            authHost: authHost,
            ended: ended.future,
          ),
        )
      : null;
  if (go != true) {
    drop();
    if (ended.isCompleted) {
      tell((await ended.future).message);
      return;
    }
    gateway.cancelSignIn(s.id);
    tell('Sign-in cancelled.');
    return;
  }
  try {
    await host.openSignIn(s.url, s.providerName);
  } on HostError catch (e) {
    final noBrowser = e.code == 'no_browser';
    gateway.cancelSignIn(s.id, noBrowser: noBrowser);
    if (noBrowser) {
      tell(
        (await _terminalState(states, 'Sign-in failed: no browser')).message,
      );
    } else {
      drop();
      tell(errorText(e));
    }
    return;
  }
  if (!stage.mounted) {
    gateway.cancelSignIn(s.id);
    drop();
    return;
  }
  final result = await showSignInSheet(
    stage,
    gateway: gateway,
    host: host,
    signIn: s,
    states: states,
  );
  tell(result?.message);
}

/// The terminal state Rust sends on [states] (e.g. `Sign-in failed: no browser` after a cancel
/// with `noBrowser`); [fallback] as a failure if Rust says nothing in time.
Future<UiSignInState> _terminalState(
  Stream<UiSignInState> states,
  String fallback,
) async {
  final failed = UiSignInState(phase: UiSignInPhase.failed, message: fallback);
  try {
    return await states
        .firstWhere((s) => isTerminal(s.phase))
        .timeout(const Duration(seconds: 2), onTimeout: () => failed);
  } catch (_) {
    return failed;
  }
}

/// What [startMcpSignIn] shows when Rust sent no sign-in host for the confirm sheet.
const noAuthHost =
    'Sign-in failed: PiDroid could not tell which site the sign-in page is on.';

/// How the finding step ended: the started sign-in, or the start's error. [cancelled]: Cancel
/// was tapped first (a sign-in that started anyway is ended, never confirmed).
class _Found {
  const _Found.started(UiSignIn this.signIn, {required this.cancelled})
    : error = null;
  const _Found.failed(Object this.error) : signIn = null, cancelled = false;

  final UiSignIn? signIn;
  final Object? error;
  final bool cancelled;
}

/// `Finding <server>'s sign-in page…` until [start] ends; it then pops with the outcome.
/// **Cancel** and Back ask Rust to end the start, which then fails with `Sign-in cancelled.`.
class _FindingSheet extends StatefulWidget {
  const _FindingSheet({
    required this.server,
    required this.start,
    required this.onCancel,
  });

  final String server;
  final Future<UiSignIn> start;
  final VoidCallback onCancel;

  @override
  State<_FindingSheet> createState() => _FindingSheetState();
}

class _FindingSheetState extends State<_FindingSheet> {
  bool _cancelled = false;

  @override
  void initState() {
    super.initState();
    widget.start.then(
      (s) => _end(_Found.started(s, cancelled: _cancelled)),
      onError: (Object e) => _end(_Found.failed(e)),
    );
  }

  void _end(_Found found) {
    if (mounted) Navigator.of(context).pop(found);
  }

  void _cancel() {
    if (_cancelled) return;
    setState(() => _cancelled = true);
    widget.onCancel();
  }

  @override
  Widget build(BuildContext context) => PopScope(
    canPop: false,
    onPopInvokedWithResult: (didPop, _) {
      if (!didPop) _cancel();
    },
    child: Padding(
      padding: const EdgeInsets.all(16),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(
            "Finding ${widget.server}'s sign-in page…",
            style: Theme.of(context).textTheme.titleMedium,
          ),
          const SizedBox(height: 16),
          const LinearProgressIndicator(),
          const SizedBox(height: 16),
          Align(
            alignment: AlignmentDirectional.centerEnd,
            child: TextButton(
              onPressed: _cancelled ? null : _cancel,
              child: const Text('Cancel'),
            ),
          ),
        ],
      ),
    ),
  );
}

/// `Sign in to <server> at <host>?` (D8): the one Phase 5 screen where a covered host name
/// would send the user to a hostile sign-in page, so it holds the overlay shield
/// ([CardShield]) from `initState` to `dispose`, and its buttons arm ([ArmedButtons]) on
/// what Rust sent (the server and the host). Pops `true` for **Continue**, `false` for
/// **Cancel**; Back pops `null`, and so does the session ending first ([ended], e.g. its
/// timeout), so Continue never opens the browser on an ended session.
class _ConfirmSheet extends StatefulWidget {
  const _ConfirmSheet({
    required this.host,
    required this.signIn,
    required this.authHost,
    required this.ended,
  });

  final Host host;
  final UiSignIn signIn;

  /// Completes when the session reaches a terminal state.
  final Future<UiSignInState> ended;

  /// [UiSignIn.authHost], which Rust sent.
  final String authHost;

  @override
  State<_ConfirmSheet> createState() => _ConfirmSheetState();
}

class _ConfirmSheetState extends State<_ConfirmSheet> {
  bool _popped = false;

  @override
  void initState() {
    super.initState();
    CardShield.acquire(widget.host);
    widget.ended.then((_) => _pop(null));
  }

  /// Pops once with [go], while this sheet is the top route.
  void _pop(bool? go) {
    if (_popped || !mounted) return;
    if (ModalRoute.of(context)?.isCurrent != true) return;
    _popped = true;
    Navigator.of(context).pop(go);
  }

  @override
  void didUpdateWidget(covariant _ConfirmSheet old) {
    super.didUpdateWidget(old);
    if (old.host != widget.host) {
      CardShield.acquire(widget.host);
      CardShield.release(old.host);
    }
  }

  @override
  void dispose() {
    CardShield.release(widget.host);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final s = widget.signIn;
    final server = s.providerName;
    final authHost = widget.authHost;
    return Padding(
      padding: const EdgeInsets.all(16),
      child: ArmedButtons(
        contentKey: (server, authHost),
        builder: (context, armed) => Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(
              'Sign in to $server at $authHost?',
              style: Theme.of(context).textTheme.titleMedium,
            ),
            const SizedBox(height: 8),
            Text('PiDroid opens $authHost in your browser.'),
            const SizedBox(height: 16),
            Row(
              mainAxisAlignment: MainAxisAlignment.end,
              children: [
                TextButton(
                  onPressed: armed ? () => _pop(false) : null,
                  child: const Text('Cancel'),
                ),
                const SizedBox(width: 8),
                FilledButton(
                  onPressed: armed ? () => _pop(true) : null,
                  child: const Text('Continue'),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}
