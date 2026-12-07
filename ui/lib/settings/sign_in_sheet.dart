import 'dart:async';

// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api/types.dart';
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
