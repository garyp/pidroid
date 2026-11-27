// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../gateway/gateway.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import 'trusted_frame.dart';

/// An Inbox notice (its text is Rust's) with **Dismiss**. A `CapabilityRequired` notice can
/// grant its capability, so it is trusted UI: drawn in a [TrustedFrame] with
/// **Allow for 1 hour** and **Always allow**.
class NoticeCard extends StatelessWidget {
  const NoticeCard({super.key, required this.notice, required this.gateway});

  final UiNotice notice;
  final Gateway gateway;

  bool get _grants =>
      notice.kind == 'CapabilityRequired' && notice.capability != null;

  Future<void> _run(BuildContext context, Future<void> Function() call) async {
    final messenger = ScaffoldMessenger.maybeOf(context);
    try {
      await call();
    } on UiError catch (e) {
      messenger?.showSnackBar(SnackBar(content: Text(e.message)));
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final content = Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text(notice.title, style: theme.textTheme.titleSmall),
        const SizedBox(height: 4),
        Text(notice.body, style: theme.textTheme.bodyMedium),
        if (_grants) ...[
          const SizedBox(height: 4),
          Text(
            notice.capability!,
            style: theme.textTheme.bodyMedium?.copyWith(
              fontFamily: 'monospace',
            ),
          ),
        ],
        const SizedBox(height: 8),
        Wrap(
          alignment: WrapAlignment.end,
          spacing: 8,
          runSpacing: 4,
          children: [
            TextButton(
              onPressed: () =>
                  _run(context, () => gateway.dismissNotice(notice.id)),
              child: const Text('Dismiss'),
            ),
            if (_grants) ...[
              OutlinedButton(
                onPressed: () => _run(
                  context,
                  () => gateway.grantFromNotice(notice.id, UiScope.oneHour),
                ),
                child: const Text('Allow for 1 hour'),
              ),
              FilledButton(
                onPressed: () => _run(
                  context,
                  () => gateway.grantFromNotice(notice.id, UiScope.always),
                ),
                child: const Text('Always allow'),
              ),
            ],
          ],
        ),
      ],
    );
    if (_grants) return TrustedFrame(child: content);
    return Card(
      margin: EdgeInsets.zero,
      child: Padding(padding: const EdgeInsets.all(16), child: content),
    );
  }
}
