import 'package:material_ui/material_ui.dart';

import '../conversation/model_picker.dart' show withModelPick;
import '../gateway/gateway.dart';
import '../host.dart';
import '../settings/extensions_page.dart';
import '../settings/sign_in_sheet.dart';
import '../settings/version_page.dart';
import '../src/rust/ui/api.dart' hide startMcpSignIn;
import '../src/rust/ui/api/types.dart';
import 'keys_note.dart';
import 'trusted_frame.dart';

/// The button of an update's notice that opens the version it is about.
const seeChangesLabel = 'See the changes';

/// What a failed Retry shows, in the Inbox and the conversation: Rust's own refusals (`invalid`,
/// `not_running`, `model_unavailable`: texts Rust writes) as they are; any other error (which
/// may carry the runtime's or a provider's text) as a fixed line.
String retryFailure(UiError e) => switch (e.code) {
  'invalid' || 'not_running' || 'model_unavailable' => e.message,
  _ => 'The retry failed; see the conversation.',
};

/// An Inbox notice (its text is Rust's) with **Dismiss**. A `CapabilityRequired` notice can
/// grant its capability, so it is trusted UI: drawn in a [TrustedFrame] with
/// **Always allow**. A `RunFailed` notice can retry its
/// conversation's failed run (**Retry**), in a [TrustedFrame] too, and so can an
/// `ExtensionFaulted` one turn its extension off (**Turn off `<ext>`**, the name Rust checked
/// and put in [UiNotice.extension_]), which dismisses it, and a `TasksBlocked` one stop the
/// tasks blocked on a turned-off extension (**Stop them**; Rust aborts them and dismisses
/// it). An extension notice (`ExtensionFailed`, `ExtensionFaulted`, `TasksBlocked`) also has
/// **Open Extensions** (Settings → Extensions). An `McpSignInNeeded` notice has **Sign in**
/// for the server Rust put in [UiNotice.mcpServer] (P12): it starts the same finding, confirm
/// and browser steps as Settings ([startMcpSignIn]), and answers nothing by itself (the
/// confirm sheet arms its own buttons), so it is not armed. An update that changed some of the
/// carried-over changes, or could not carry them over, has **See the changes**, which opens
/// their version ([VersionPage]).
/// One action runs at a time: a double tap sends one call.
class NoticeCard extends StatefulWidget {
  const NoticeCard({
    super.key,
    required this.notice,
    required this.gateway,
    required this.host,
  });

  final UiNotice notice;
  final Gateway gateway;
  final Host host;

  @override
  State<NoticeCard> createState() => _NoticeCardState();
}

class _NoticeCardState extends State<NoticeCard> {
  /// An action is in flight; every button is disabled.
  bool _busy = false;

  UiNotice get _notice => widget.notice;

  bool get _grants =>
      _notice.kind == 'CapabilityRequired' && _notice.request != null;

  bool get _retries => _notice.kind == 'RunFailed';

  /// The extension this notice can turn off.
  String? get _turnsOff =>
      _notice.kind == 'ExtensionFaulted' ? _notice.extension_ : null;

  bool get _stopsTasks => _notice.kind == 'TasksBlocked';

  /// The MCP server this notice signs in to.
  String? get _signsIn =>
      _notice.kind == 'McpSignInNeeded' ? _notice.mcpServer : null;

  bool get _aboutExtensions =>
      _notice.kind == 'ExtensionFailed' ||
      _notice.kind == 'ExtensionFaulted' ||
      _stopsTasks;

  @override
  void didUpdateWidget(NoticeCard old) {
    super.didUpdateWidget(old);
    if (old.notice.id != _notice.id) _busy = false;
  }

  /// Runs [call]; a [UiError] shows `failure(e)` when given, else its message.
  Future<void> _run(
    Future<void> Function() call, {
    String Function(UiError)? failure,
  }) async {
    if (_busy) return;
    setState(() => _busy = true);
    final messenger = ScaffoldMessenger.maybeOf(context);
    try {
      await call();
    } on UiError catch (e) {
      messenger?.showSnackBar(
        SnackBar(content: Text(failure?.call(e) ?? e.message)),
      );
    } finally {
      // On success the notice leaves the list; re-enabling then is harmless.
      if (mounted) setState(() => _busy = false);
    }
  }

  /// **Sign in**: the sign-in shows its own outcome.
  Future<void> _signIn(String server) async {
    if (_busy) return;
    setState(() => _busy = true);
    try {
      await startMcpSignIn(context, widget.gateway, widget.host, server);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final gateway = widget.gateway;
    final id = _notice.id;
    final content = Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        SelectionArea(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Text(_notice.title, style: theme.textTheme.titleSmall),
              const SizedBox(height: 4),
              Text(_notice.body, style: theme.textTheme.bodyMedium),
              if (_grants) ...[
                const SizedBox(height: 4),
                Text(
                  _notice.request!,
                  style: theme.textTheme.bodyMedium?.copyWith(
                    fontFamily: 'monospace',
                  ),
                ),
                // Rust's line naming the saved keys the grant lets requests use (C22).
                if (_notice.keysNote case final note?) ...[
                  const SizedBox(height: 8),
                  KeysNote(note),
                ],
              ],
            ],
          ),
        ),
        const SizedBox(height: 8),
        Wrap(
          alignment: WrapAlignment.end,
          spacing: 8,
          runSpacing: 4,
          children: [
            TextButton(
              onPressed: _busy
                  ? null
                  : () => _run(() => gateway.dismissNotice(id)),
              child: const Text('Dismiss'),
            ),
            if (_notice.jsVersion case final version?)
              TextButton(
                onPressed: () => Navigator.of(context).push(
                  MaterialPageRoute<void>(
                    builder: (_) => VersionPage(
                      gateway: gateway,
                      host: widget.host,
                      id: version,
                      showChanged: true,
                    ),
                  ),
                ),
                child: const Text(seeChangesLabel),
              ),
            if (_aboutExtensions)
              TextButton(
                onPressed: () => Navigator.of(context).push(
                  MaterialPageRoute<void>(
                    builder: (_) => ExtensionsPage(gateway: gateway),
                  ),
                ),
                child: const Text('Open Extensions'),
              ),
            if (_turnsOff case final ext?)
              FilledButton(
                onPressed: _busy
                    ? null
                    : () => _run(() async {
                        await gateway.setExtensionActive(ext, null);
                        await gateway.dismissNotice(id);
                      }),
                child: Text('Turn off $ext'),
              ),
            if (_signsIn case final server?)
              FilledButton(
                onPressed: _busy ? null : () => _signIn(server),
                child: const Text('Sign in'),
              ),
            if (_stopsTasks)
              FilledButton(
                onPressed: _busy
                    ? null
                    : () => _run(() => gateway.stopBlockedTasks(id)),
                child: const Text('Stop them'),
              ),
            if (_retries)
              FilledButton(
                onPressed: _busy
                    ? null
                    : () => _run(
                        // A model pi-ai no longer lists asks for another for the
                        // notice's conversation first, then retries (the owner: never
                        // stuck without a way to pick).
                        () => switch (_notice.conversationId) {
                          final c? => withModelPick(
                            context,
                            gateway,
                            () => gateway.retryNotice(id),
                            conversationId: c,
                            host: widget.host,
                          ),
                          null => gateway.retryNotice(id),
                        },
                        failure: retryFailure,
                      ),
                child: const Text('Retry'),
              ),
            // A notice is of no conversation, so it grants everywhere or not at all.
            if (_grants)
              FilledButton(
                onPressed: _busy
                    ? null
                    : () => _run(
                        () => gateway.grantFromNotice(id, UiScope.always),
                      ),
                child: const Text('Always allow'),
              ),
          ],
        ),
      ],
    );
    if (_grants ||
        _retries ||
        _stopsTasks ||
        _turnsOff != null ||
        _signsIn != null) {
      return TrustedFrame(child: content);
    }
    return Card(
      margin: EdgeInsets.zero,
      child: Padding(padding: const EdgeInsets.all(16), child: content),
    );
  }
}
