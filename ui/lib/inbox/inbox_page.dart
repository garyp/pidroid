import 'dart:async';

import 'package:a2ui_core/a2ui_core.dart' show OpenUrlCallback;
import 'package:material_ui/material_ui.dart';

import '../catalog.dart' show SurfaceServices;
import '../conversation/ui_slots.dart' show UiCustomInputView;
import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import '../trusted/approval_card.dart';
import '../trusted/extension_card.dart';
import '../trusted/notice_card.dart';
import '../trusted/skill_card.dart';
import '../trusted/source_card.dart';
import '../arrival_time.dart';

/// The Inbox: every pending approval as its trusted card, newest first, then each waiting
/// question as its conversation shows it, newest first, then each extension
/// proposal's install card (oldest first), then each skill proposal's card (oldest first), then
/// the notices. Each entry is headed by when it arrived ([ArrivalTime]), if recorded.
class InboxPage extends StatefulWidget {
  const InboxPage({
    super.key,
    required this.gateway,
    required this.host,
    required this.onOpenConversation,
    this.openUrl,
  });

  final Gateway gateway;
  final Host host;

  /// Shows conversation [id] in Chat.
  final void Function(String id) onOpenConversation;

  /// Opens a link in a question's surface; with none, such a link does nothing.
  final OpenUrlCallback? openUrl;

  @override
  State<InboxPage> createState() => _InboxPageState();
}

class _InboxPageState extends State<InboxPage> {
  UiInbox? _inbox;
  String? _error;
  StreamSubscription<List<UiConversationMeta>>? _titlesSub;

  /// The listed conversations' titles by id, which a card names its own by; null until the
  /// first list.
  Map<String, String>? _titles;
  StreamSubscription<UiInbox>? _sub;

  @override
  void initState() {
    super.initState();
    _titlesSub = widget.gateway.conversations().listen(
      (rows) => setState(() => _titles = {for (final r in rows) r.id: r.title}),
      // Without a list no card names its conversation.
      onError: (Object _) => setState(() => _titles ??= const {}),
    );
    _sub = widget.gateway.inbox().listen(
      (inbox) => setState(() {
        _inbox = inbox;
        _error = null;
      }),
      onError: (Object e) =>
          setState(() => _error = e is UiError ? e.message : '$e'),
    );
  }

  @override
  void dispose() {
    _sub?.cancel();
    _titlesSub?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final inbox = _inbox;
    if (_error case final error?) return _Centered(error);
    if (inbox == null) return const SizedBox.shrink();
    if (inbox.approvals.isEmpty &&
        inbox.questions.isEmpty &&
        inbox.extensions.isEmpty &&
        inbox.skills.isEmpty &&
        inbox.source == null &&
        inbox.notices.isEmpty) {
      return const _Centered('Nothing needs you.');
    }
    // Rust lists approvals oldest first; the Inbox shows the newest first.
    final approvals = [...inbox.approvals]
      ..sort((a, b) => b.createdMs.compareTo(a.createdMs));
    final gateway = widget.gateway;
    return ListView(
      padding: const EdgeInsets.all(12),
      children: [
        for (final a in approvals)
          Padding(
            key: ValueKey('approval:${a.id}'),
            padding: const EdgeInsets.only(bottom: 12),
            child: _Entry(
              atMs: a.createdMs,
              card: ApprovalCard(
                key: ValueKey(a.id),
                approval: a,
                host: widget.host,
                conversationTitle: _titles?[a.conversationId],
                // No row for a request with no conversation, or one the list lacks.
                onOpenConversation: switch (a.conversationId) {
                  final id? when _titles?.containsKey(id) ?? true =>
                    () => widget.onOpenConversation(id),
                  _ => null,
                },
                onAnswer: (allow, scope, reach) => gateway.answerApproval(
                  a.id,
                  allow: allow,
                  scope: scope,
                  reach: reach,
                ),
                onPick: (scope, ids) =>
                    gateway.answerPickedApproval(a.id, scope: scope, ids: ids),
              ),
            ),
          ),
        for (final q in inbox.questions)
          Padding(
            key: ValueKey('question:${q.input.runId}:${q.input.n}'),
            padding: const EdgeInsets.only(bottom: 12),
            child: _Entry(
              // A dialog stored by an earlier release records no time.
              atMs: q.atMs == BigInt.zero ? null : q.atMs.toInt(),
              card: _Question(
                question: q,
                gateway: gateway,
                host: widget.host,
                openUrl: widget.openUrl ?? (_) async {},
                conversationTitle: _titles?[q.conversationId],
                onOpenConversation: () =>
                    widget.onOpenConversation(q.conversationId),
              ),
            ),
          ),
        for (final p in inbox.extensions)
          Padding(
            key: ValueKey('extension:${p.id}'),
            padding: const EdgeInsets.only(bottom: 12),
            child: _Entry(
              atMs: p.createdMs,
              card: ExtensionCard(
                key: ValueKey(p.id),
                proposal: p,
                gateway: gateway,
                host: widget.host,
              ),
            ),
          ),
        if (inbox.source case final s?)
          Padding(
            key: ValueKey('source:${s.id}'),
            padding: const EdgeInsets.only(bottom: 12),
            child: _Entry(
              atMs: s.createdMs,
              card: SourceCard(
                key: ValueKey(s.id),
                proposal: s,
                gateway: gateway,
                host: widget.host,
              ),
            ),
          ),
        for (final s in inbox.skills)
          Padding(
            key: ValueKey('skill:${s.id}'),
            padding: const EdgeInsets.only(bottom: 12),
            child: _Entry(
              atMs: s.createdMs,
              card: SkillCard(
                key: ValueKey(s.id),
                proposal: s,
                gateway: gateway,
                host: widget.host,
              ),
            ),
          ),
        for (final n in inbox.notices)
          Padding(
            key: ValueKey('notice:${n.id}'),
            padding: const EdgeInsets.only(bottom: 12),
            child: _Entry(
              atMs: n.atMs,
              card: NoticeCard(notice: n, gateway: gateway, host: widget.host),
            ),
          ),
      ],
    );
  }
}

/// A waiting question: its conversation, then the dialog as the conversation shows it, which
/// is answered here the same way.
class _Question extends StatelessWidget {
  const _Question({
    required this.question,
    required this.gateway,
    required this.host,
    required this.openUrl,
    required this.conversationTitle,
    required this.onOpenConversation,
  });

  final UiQuestion question;
  final Gateway gateway;
  final Host host;
  final OpenUrlCallback openUrl;
  final String? conversationTitle;
  final VoidCallback onOpenConversation;

  Future<void> _cancel(BuildContext context) async {
    try {
      await gateway.answerCustomInput(
        question.input.runId,
        question.input.n,
        null,
      );
    } on UiError catch (e) {
      if (context.mounted) {
        ScaffoldMessenger.of(context)
            .showSnackBar(SnackBar(content: Text(e.message)));
      }
    }
  }

  @override
  Widget build(BuildContext context) => Card(
    margin: EdgeInsets.zero,
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Align(
          alignment: AlignmentDirectional.centerStart,
          child: TextButton(
            onPressed: onOpenConversation,
            child: Text(
              conversationTitle ?? 'Open conversation',
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
          ),
        ),
        SurfaceServices(
          gateway: gateway,
          host: host,
          openUrl: openUrl,
          child: UiCustomInputView(
            input: question.input,
            conversationId: question.conversationId,
            onCancel: () => _cancel(context),
            // The dialog takes a share of this, as it does of the chat's height.
            room: MediaQuery.sizeOf(context).height,
          ),
        ),
      ],
    ),
  );
}

/// A card under the time it arrived, which a card without one goes without.
class _Entry extends StatelessWidget {
  const _Entry({required this.atMs, required this.card});

  final int? atMs;
  final Widget card;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      if (atMs case final ms?)
        ArrivalTime(ms, key: const ValueKey('arrival-time')),
      card,
    ],
  );
}

class _Centered extends StatelessWidget {
  const _Centered(this.text);

  final String text;

  @override
  Widget build(BuildContext context) => Center(
    child: Padding(
      padding: const EdgeInsets.all(24),
      child: Text(text, textAlign: TextAlign.center),
    ),
  );
}
