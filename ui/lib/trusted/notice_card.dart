// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../gateway/gateway.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import 'trusted_frame.dart';

/// What a failed Retry shows, in the Inbox and the conversation: Rust's own refusals (`invalid`,
/// `not_running`: texts Rust writes) as they are; any other error (which may carry the
/// runtime's or a provider's text) as a fixed line.
String retryFailure(UiError e) => switch (e.code) {
  'invalid' || 'not_running' => e.message,
  _ => 'The retry failed; see the conversation.',
};

/// An Inbox notice (its text is Rust's) with **Dismiss**. A `CapabilityRequired` notice can
/// grant its capability, so it is trusted UI: drawn in a [TrustedFrame] with
/// **Allow for 1 hour** and **Always allow**. A `RunFailed` notice can retry its
/// conversation's failed run (**Retry**), in a [TrustedFrame] too. One action runs at a time:
/// a double tap sends one call.
class NoticeCard extends StatefulWidget {
  const NoticeCard({super.key, required this.notice, required this.gateway});

  final UiNotice notice;
  final Gateway gateway;

  @override
  State<NoticeCard> createState() => _NoticeCardState();
}

class _NoticeCardState extends State<NoticeCard> {
  /// An action is in flight; every button is disabled.
  bool _busy = false;

  UiNotice get _notice => widget.notice;

  bool get _grants =>
      _notice.kind == 'CapabilityRequired' && _notice.capability != null;

  bool get _retries => _notice.kind == 'RunFailed';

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
                  _notice.capability!,
                  style: theme.textTheme.bodyMedium?.copyWith(
                    fontFamily: 'monospace',
                  ),
                ),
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
            if (_retries)
              FilledButton(
                onPressed: _busy
                    ? null
                    : () => _run(
                        () => gateway.retryNotice(id),
                        failure: retryFailure,
                      ),
                child: const Text('Retry'),
              ),
            if (_grants) ...[
              OutlinedButton(
                onPressed: _busy
                    ? null
                    : () => _run(
                        () => gateway.grantFromNotice(id, UiScope.oneHour),
                      ),
                child: const Text('Allow for 1 hour'),
              ),
              FilledButton(
                onPressed: _busy
                    ? null
                    : () => _run(
                        () => gateway.grantFromNotice(id, UiScope.always),
                      ),
                child: const Text('Always allow'),
              ),
            ],
          ],
        ),
      ],
    );
    if (_grants || _retries) return TrustedFrame(child: content);
    return Card(
      margin: EdgeInsets.zero,
      child: Padding(padding: const EdgeInsets.all(16), child: content),
    );
  }
}
