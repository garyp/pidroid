import 'dart:async';

import 'package:intl/intl.dart';
import 'package:material_ui/material_ui.dart';

import '../agent_frame.dart';
import '../catalog.dart';
import '../gateway/gateway.dart';
import '../host.dart';
import '../safe_markdown.dart';
import '../shell.dart';
import '../arrival_time.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import '../trusted/approval_card.dart';
import '../trusted/review_card.dart';
import '../trusted/notice_card.dart' show retryFailure;
import 'feed_scroll.dart';
import 'full_text_page.dart';
import 'inline_surface.dart';
import 'model_picker.dart';
import 'overlay.dart';
import 'run_row.dart';
import 'step_group.dart';
import 'step_group_line.dart';
import 'thinking_row.dart';
import 'tool_row.dart';
import 'ui_slots.dart';

/// More than the height of a step's row, mostly ([_ConversationPageState._toggleSteps]).
const _extentPerStep = 200.0;

/// Feed entries that come and go with the run or the window, never the feed's centre row.
const _passingRows = {
  'earlier',
  'later',
  'retry',
  'stopped',
  'failure',
  'retry-run',
  'streaming',
};

/// The sliver that holds the centre row and those older than it.
const _centerSliver = ValueKey('feed-center');

/// The id of feed entry [entry]; empty for one without a key.
String _rowId(Widget entry) => switch (entry.key) {
  ValueKey<String>(:final value) => value,
  _ => '',
};

/// Whether the row [id] stays in the feed, so that it can be its centre.
bool _canCentre(String id) =>
    id.isNotEmpty &&
    !_passingRows.contains(id) &&
    !id.startsWith('waiting-') &&
    !id.startsWith('approval:') &&
    !id.startsWith('review:');

/// A search's match the conversation could not be opened at.
const jumpFailed = "Couldn't jump to the match.";

/// Under an install card while a reply is still coming.
const heldCardLine =
    'Answer here once the reply is finished, or now in the Inbox.';

/// The conversation (spec §7.6): its items with the live state laid over them ([overlay]),
/// newest at the bottom. A pending approval whose call is on screen shows as its trusted card
/// under the call's row; a codemode script's nested calls ask under the script's row.
///
/// Every feed row is runtime-reported (Rust's `UiItem`, `UiSlot` and `UiLive`), and the
/// runtime can forge any of them, user rows included. So all feed content (user bubbles,
/// assistant and streamed text, tool rows, the failure line) sits inside an
/// [AgentContentFrame]; only PiDroid's own chrome (approval cards, status icons, the
/// composer, "Show older messages", **Pin to Home**, the [ThinkingRow] header and redacted note) is
/// drawn outside one. An assistant entry's thinking is a [ThinkingRow], collapsed, above its
/// answer; while an answer streams, its thinking so far is one above the streamed text.
///
/// Consecutive thinking and tool rows fold into one line ([groupSteps], [stepEntries]);
/// what the user needs to see or answer stays in view.
///
/// A done `render_ui` call shows each surface it created as an [InlineSurface], with every
/// later update to it folded in ([surfaceTracks]: a conversation is a canvas, Task 4), unless a
/// later call created that surface again: then it shows `Replaced below`. A surface a later
/// call deleted shows `Removed` ([InlineSurface]). A call that updated a surface shows
/// `Updated "<id>" above`. Other tool rows use the tool views ([ToolRow]).
///
/// The shell's app bar shows the conversation's title; its drawer lists the conversations.
/// Above the feed, the status row ([UiSlotRow]) shows what extensions put in the status
/// slots; the `status-line` built-in's segment (model, thinking level, context use) opens the
/// model picker. With nothing to show, the row takes no height.
class ConversationPage extends StatefulWidget {
  const ConversationPage({
    super.key,
    required this.gateway,
    required this.host,
    this.liveRuns = const [],
    this.target,
  });

  final Gateway gateway;

  /// Reaches Providers' sign-in from the model picker.
  final Host host;

  /// The task ids of the conversation's extension runs that have not ended
  /// (`UiSlots.liveRuns`), for the run rows' status.
  final List<String> liveRuns;

  /// The message to open at. Once the conversation holds it the page goes there, tints it
  /// until a touch or a moment has passed, and sets this back to null.
  final ValueNotifier<FeedTarget?>? target;

  @override
  State<ConversationPage> createState() => _ConversationPageState();
}

class _ConversationPageState extends State<ConversationPage> {
  UiConversation? _conv;
  UiLive _live = const UiLive(
    busy: false,
    waiting: [],
    slots: [],
    loaded: false,
  );
  List<UiAsk> _asks = const [];
  String? _error;
  bool _loading = false;

  /// The id of the feed's centre row (see [FeedScrollController]); null: the newest, as in
  /// a plain reversed list.
  String? _center;

  /// The next build picks a centre row anew, from those on screen.
  bool _recenter = false;

  /// A page is on its way: the feed stays put.
  bool _paging = false;

  /// The page asked for and not shown yet, if any: **Show newer messages**'s, or another.
  ({bool later})? _due;

  /// A Retry is in flight.
  bool _retrying = false;

  /// The tool views (the built-ins' and the installed versions'), read again on each
  /// [Gateway.watchExtensions] event.
  List<UiToolView> _views = const [];

  /// The installed extensions' active versions (`<ext>@<ver>`), for [ToolRow.active].
  Set<String> _active = const {};

  /// The `/` sheet's command labels by command id (`<ext>/<name>`), for the run rows; read
  /// again with the tool views.
  Map<String, String> _commandLabels = const {};
  final _subs = <StreamSubscription<Object>>[];

  /// The task ids of the run rows seen. A new one reads the command labels again: they change
  /// as extensions do.
  final _runs = <String>{};

  /// The row keys of the steps in the runs the user opened ([StepGroup.isOpen]).
  final _openSteps = <String>{};

  /// The thinking streaming at the last build (null if none).
  String? _thinking;

  /// Whether the newest streamed thinking is yet to land as an item, and the key of the last
  /// item when it began to stream (null if there was none).
  bool _landing = false;
  String? _streamedAfter;

  final _scroll = FeedScrollController();

  /// The reviews whose card has been in the feed.
  final _seenReviews = <String>{};

  /// The review whose tall card the feed was taken to the start of, and its row's key, until
  /// it is answered.
  ({String id, String row})? _revealed;

  /// The feed's entries as last built.
  List<Widget> _entries = const [];

  /// A jump to the target is under way.
  bool _jumping = false;

  /// The key of the tinted message, and when the tint goes.
  String? _tinted;
  Timer? _fade;

  /// Room to build beyond the screen for the one frame that keeps a run's line in place.
  double? _cacheExtent;

  Gateway get _gateway => widget.gateway;

  @override
  void initState() {
    super.initState();
    widget.target?.addListener(_targeted);
    void failed(Object e) =>
        setState(() => _error = e is UiError ? e.message : '$e');
    _subs
      ..add(
        _gateway.conversation().listen((c) {
          final due = _due;
          _due = null;
          // Back at the newest end (Jump to latest, or a message sent): show it. A later page
          // that gets there stays where the reader is.
          if (due?.later != true &&
              (_conv?.hasLater ?? false) &&
              !c.hasLater &&
              _conv?.conversationId == c.conversationId) {
            _centerNewest();
            _toNewest();
          }
          if (due != null) {
            WidgetsBinding.instance.addPostFrameCallback(
              (_) => _paging = false,
            );
          }
          setState(() {
            // Another conversation's rows may reuse keys.
            if (_conv?.conversationId != c.conversationId) {
              _openSteps.clear();
              _thinking = null;
              _landing = false;
              _seenReviews.clear();
              _revealed = null;
              _centerNewest();
              _untint();
              if (widget.target?.value case final target?
                  when _conv != null &&
                      target.conversationId != c.conversationId) {
                widget.target!.value = null;
              }
            }
            _conv = c;
            _error = null;
          });
          var added = false;
          for (final item in c.items) {
            if (item.run case final run?) added |= _runs.add(run.taskId);
          }
          if (added) _loadCommands();
        }, onError: failed),
      )
      ..add(
        _gateway.live().listen(
          (l) => setState(() => _live = l),
          onError: (Object _) {},
        ),
      )
      ..add(
        _gateway.inbox().listen((i) {
          _answered([for (final ask in i.asks) ?ask.review]);
          setState(() => _asks = i.asks);
        }, onError: (Object _) {}),
      );
    _loadViews();
    // An install, rollback or removal can change the installed versions' views, and which
    // of them may send actions.
    _subs.add(
      _gateway.watchExtensions().listen((l) {
        setState(
          () => _active = {
            for (final e in l)
              if (e.active case final v?) '${e.name}@$v',
          },
        );
        _loadViews();
      }, onError: (Object _) {}),
    );
  }

  void _loadViews() {
    _gateway.toolViews().then(
      (v) {
        if (mounted) setState(() => _views = v);
      },
      // No views: every row is the fallback row.
      onError: (Object _) {},
    );
    _loadCommands();
  }

  void _loadCommands() {
    _gateway.commands().then(
      (l) {
        if (!mounted) return;
        setState(() => _commandLabels = {for (final c in l) c.id: c.label});
      },
      // No labels: run rows name the command as it was registered.
      onError: (Object _) {},
    );
  }

  @override
  void dispose() {
    for (final s in _subs) {
      s.cancel();
    }
    widget.target?.removeListener(_targeted);
    _fade?.cancel();
    _scroll.dispose();
    super.dispose();
  }

  void _targeted() {
    if (widget.target!.value != null) setState(() {});
  }

  /// Makes the newest row the feed's centre again, at the newest end.
  void _centerNewest() {
    _recenter = false;
    if (_center == null) return;
    _center = null;
    _scroll.centerAt(0);
  }

  /// A review's card first shows from its start: one taller than the feed, which the newest
  /// end would show from its buttons, is scrolled to the top and held there while the reply
  /// arrives under it.
  void _revealTallCards(List<ChatRow> rows) {
    for (final row in rows) {
      for (final review in row.reviews) {
        if (!_seenReviews.add(review.id)) continue;
        // A search's match comes first.
        if (review.applying || widget.target?.value != null) continue;
        final key = rowKey(row);
        WidgetsBinding.instance.addPostFrameCallback((_) async {
          if (!mounted || !_scroll.cutsOff(key)) return;
          _revealed = (id: review.id, row: key);
          // Centred on the row before it, the card's row grows and shrinks downwards, so its
          // start stays where it is.
          final at = _entries.indexWhere((e) => _rowId(e) == key);
          final before = _entries
              .take(at < 0 ? 0 : at)
              .map(_rowId)
              .where(_canCentre)
              .lastOrNull;
          await _showFromTop(key, centre: before ?? key);
        });
      }
    }
  }

  /// Scrolls row [id] to the top of the feed, with [centre] as the centre row: what arrives
  /// under it then does not move it. False if it is not built.
  Future<bool> _showFromTop(String id, {required String centre}) async {
    setState(() {
      _center = centre;
      _recenter = false;
      _scroll.centerAt(0);
    });
    await WidgetsBinding.instance.endOfFrame;
    return mounted && await _scroll.reveal(id);
  }

  /// Once the revealed card is answered (`reviews` no longer has it waiting), the feed follows
  /// its newest row again, unless the user has gone elsewhere in it.
  void _answered(List<UiReview> reviews) {
    final revealed = _revealed;
    if (revealed == null ||
        reviews.any((r) => r.id == revealed.id && !r.applying)) {
      return;
    }
    _revealed = null;
    // Asked before the card leaves the feed.
    if (!_scroll.showing(revealed.row)) return;
    _scroll.touched();
    _centerNewest();
    _toNewest();
  }

  /// Goes to the target once the frame that holds its entry is laid out.
  void _jumpWhenHeld(String conversationId) {
    final target = widget.target?.value;
    if (_jumping ||
        target == null ||
        target.conversationId != conversationId ||
        !_entries.any((e) => _rowId(e) == target.entryId)) {
      return;
    }
    _jumping = true;
    WidgetsBinding.instance.addPostFrameCallback((_) async {
      if (!mounted) return;
      var found = false;
      if (widget.target!.value == target) {
        // As the centre row the match is built wherever it is among the others.
        found = await _showFromTop(target.entryId, centre: target.entryId);
        if (!mounted) return;
      }
      _jumping = false;
      // Another target, or another conversation, took over meanwhile.
      if (widget.target!.value != target) return setState(() {});
      widget.target!.value = null;
      if (!found) {
        ScaffoldMessenger.maybeOf(context)
            ?.showSnackBar(const SnackBar(content: Text(jumpFailed)));
        return;
      }
      _fade?.cancel();
      _fade = Timer(const Duration(seconds: 2), _untint);
      setState(() => _tinted = target.entryId);
    });
  }

  void _untint() {
    _fade?.cancel();
    if (_tinted != null && mounted) setState(() => _tinted = null);
  }

  void _toNewest() {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && _scroll.hasClients) {
        _scroll.jumpTo(_scroll.position.minScrollExtent);
      }
    });
  }

  Future<void> _loadEarlier() => _paged(_gateway.loadEarlier, later: false);

  Future<void> _loadLater() => _paged(_gateway.loadLater, later: true);

  /// Runs [load] with the rows on screen held where they are.
  Future<void> _paged(
    Future<bool> Function() load, {
    required bool later,
  }) async {
    setState(() {
      _loading = true;
      // A centre on screen: the page then moves nothing there, whatever it drops.
      _recenter = true;
      _paging = true;
    });
    final due = _due = (later: later);
    try {
      // Nothing added: no page is coming.
      if (!await load() && _due == due) {
        _due = null;
        _paging = false;
      }
    } on UiError catch (e) {
      _due = null;
      _paging = false;
      if (mounted) {
        ScaffoldMessenger.maybeOf(context)
            ?.showSnackBar(SnackBar(content: Text(e.message)));
      }
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  /// Retries the shown conversation's failed run; a model pi-ai no longer lists asks for
  /// another first ([withModelPick]); a failure shows [retryFailure].
  Future<void> _retry(String conversationId) async {
    setState(() => _retrying = true);
    try {
      await withModelPick(
        context,
        _gateway,
        () => _gateway.retryConversation(conversationId),
        conversationId: conversationId,
        host: widget.host,
      );
    } on UiError catch (e) {
      if (mounted) {
        ScaffoldMessenger.maybeOf(context)
            ?.showSnackBar(SnackBar(content: Text(retryFailure(e))));
      }
    } finally {
      if (mounted) setState(() => _retrying = false);
    }
  }

  Future<void> _answer(String id, bool allow, UiScope scope, UiReach reach) =>
      _gateway.answerApproval(id, allow: allow, scope: scope, reach: reach);

  Widget _row(
    ChatRow row,
    UiConversation conv,
    Map<String, SurfaceTrack> tracks, {
    ValueChanged<bool>? onExpanded,
  }) {
    // [groupSteps] splits the streamed answer into its thinking, a step, and its text.
    if (row.streaming case final text?) {
      if (row.streamingThinking case final thinking?) {
        return ThinkingRow(
          text: thinking,
          redacted: false,
          streaming: true,
          onExpanded: onExpanded,
        );
      }
      return _Assistant(key: const ValueKey('streaming'), text: text);
    }
    final item = row.item;
    if (item != null && item.kind == UiItemKind.user) {
      return _whole(
        item,
        _UserBubble(
          key: ValueKey(item.key),
          text: item.text,
          origin: item.origin,
          ext: item.ext,
          skill: item.skill,
          template: item.template,
        ),
      );
    }
    if (item != null && item.kind == UiItemKind.note) {
      return _whole(
        item,
        Center(
          key: ValueKey(item.key),
          child: Text(item.text, style: Theme.of(context).textTheme.bodySmall),
        ),
      );
    }
    if (item != null && item.kind == UiItemKind.thinking) {
      return ThinkingRow(
        key: ValueKey(item.key),
        text: item.text,
        redacted: item.redacted,
        onExpanded: onExpanded,
      );
    }
    if (item != null && item.kind == UiItemKind.assistant) {
      return _whole(
        item,
        _Assistant(key: ValueKey(item.key), text: item.text, error: item.error),
      );
    }
    if (item?.run case final run?) {
      return Column(
        key: ValueKey(item!.key),
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          RunRow(
            run: run,
            status: runRowStatus(run, row.approvals, widget.liveRuns),
            label: _commandLabels['${run.ext}/${run.command}'],
          ),
          if (item.truncatedBytes > 0)
            ShowAllButton(gateway: _gateway, itemKey: item.key),
          ..._cards(row),
        ],
      );
    }
    if (item != null && row.slot == null) {
      if (renderUiCall(item) case final call?) {
        return _Surfaces(
          key: ValueKey(item.key),
          itemKey: item.key,
          call: call,
          tracks: tracks,
          conversationId: conv.conversationId,
          gateway: _gateway,
          inert: conv.hasLater,
        );
      }
    }
    return Column(
      key: ValueKey(item?.key ?? 'slot:${row.slot?.callId}'),
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        ToolRow(
          row: row,
          views: _views,
          active: _active,
          conversationId: conv.conversationId.isEmpty
              ? null
              : conv.conversationId,
          gateway: _gateway,
          onExpanded: onExpanded,
        ),
        ..._cards(row),
      ],
    );
  }

  /// [child], with **Show all** under it when the feed cut [item]'s text.
  Widget _whole(UiItem item, Widget child) => item.truncatedBytes == 0
      ? child
      : Column(
          key: ValueKey(item.key),
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            child,
            ShowAllButton(gateway: _gateway, itemKey: item.key),
          ],
        );

  /// Drops the keys of steps that are gone from [_openSteps], and adds those each open run
  /// has now, so that it stays open as they change.
  ///
  /// Streamed thinking lands as an item with another key, while the answer still streams or
  /// after it has ended; an open run is carried over to that item.
  void _keepOpen(UiConversation conv, List<FeedPart> parts) {
    final text = _live.streaming == null ? null : _live.streamingThinking;
    final thinking = text != null;
    // Live pushes coalesce, so one answer's thinking can follow another's with no build
    // between: text that does not continue the last is another's.
    final next =
        thinking && (_thinking == null || !text.startsWith(_thinking!));
    _thinking = text;
    if (_landing) {
      final at = conv.items.indexWhere((i) => i.key == _streamedAfter);
      final since = _streamedAfter != null && at < 0
          ? null
          : conv.items.skip(at + 1);
      final landed = since
          ?.where((i) => i.kind == UiItemKind.thinking)
          .firstOrNull;
      if (landed != null) {
        if (_openSteps.remove(streamedThinkingKey)) _openSteps.add(landed.key);
        _landing = false;
      } else if (since == null ||
          !thinking && since.any((i) => i.kind == UiItemKind.user)) {
        // It will not land: a later run does not open for it.
        _landing = false;
      }
    }
    if (next) {
      _landing = true;
      _streamedAfter = conv.items.lastOrNull?.key;
    }
    final open = [
      for (final part in parts.whereType<StepGroup>())
        if (part.isOpen(_openSteps)) ...part.steps.map(rowKey),
    ];
    // Ended but not landed, the stream's key is all that says its run is open.
    final pending =
        _landing && !thinking && _openSteps.contains(streamedThinkingKey);
    _openSteps
      ..clear()
      ..addAll(open.where((k) => _landing || k != streamedThinkingKey));
    if (pending) _openSteps.add(streamedThinkingKey);
  }

  void _setOpen(StepGroup group, bool open) {
    final keys = group.steps.map(rowKey);
    open ? _openSteps.addAll(keys) : _openSteps.removeAll(keys);
  }

  /// Opens or closes a run and keeps its [line] where it was on screen: the feed is reversed,
  /// so the rows that come or go under the line would move it. The line is measured after the
  /// change and the feed scrolled back by what it moved; so that it is still built then,
  /// however many rows came, that one frame builds further beyond the screen.
  void _toggleSteps(StepGroup group, bool open, BuildContext line) {
    double top() =>
        (line.findRenderObject()! as RenderBox).localToGlobal(Offset.zero).dy;
    final position = Scrollable.of(line).position;
    final before = top();
    setState(() {
      _setOpen(group, open);
      _cacheExtent = group.steps.length * _extentPerStep;
    });
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      if (line.mounted) {
        position.jumpTo(
          (position.pixels - (top() - before)).clamp(
            position.minScrollExtent,
            position.maxScrollExtent,
          ),
        );
      }
      setState(() => _cacheExtent = null);
    });
  }

  /// The feed entries of one part of the feed ([groupSteps]).
  List<Widget> _part(
    FeedPart part,
    UiConversation conv,
    Map<String, SurfaceTrack> tracks,
    Set<String> timedReplies,
  ) {
    switch (part) {
      case RowEntry(:final row):
        final entry = _timed(row, _row(row, conv, tracks), timedReplies);
        // A call's row may join a run later, or have left one.
        final call = row.slot != null || row.item?.kind == UiItemKind.tool;
        return [
          if (call)
            StepRow(key: ValueKey(rowKey(row)), child: entry)
          else
            entry,
        ];
      case DrawnEntry(:final row):
        // A script's `tools.render_ui` surfaces, as a direct call's show alone.
        final item = row.item!;
        return [
          _Surfaces(
            key: ValueKey('drawn:${item.key}'),
            itemKey: item.key,
            call: codemodeRenders(item)!,
            tracks: tracks,
            conversationId: conv.conversationId,
            gateway: _gateway,
            inert: conv.hasLater,
          ),
        ];
      case StepGroup():
        return stepEntries(
          group: part,
          open: part.isOpen(_openSteps),
          onOpen: (open) => setState(() => _setOpen(part, open)),
          onToggle: (open, line) => _toggleSteps(part, open, line),
          views: _views,
          row: (row, {onExpanded}) =>
              _row(row, conv, tracks, onExpanded: onExpanded),
        );
    }
  }

  /// [row]'s pending approval cards, each under the one before.
  List<Widget> _cards(ChatRow row) => [
    for (final approval in row.approvals)
      Padding(
        key: ValueKey('approval:${approval.id}'),
        padding: const EdgeInsets.only(top: 8),
        child: ApprovalCard(
          key: ValueKey(approval.id),
          approval: approval,
          host: widget.host,
          onAnswer: (allow, scope, reach) =>
              _answer(approval.id, allow, scope, reach),
          onPick: (scope, ids) => _gateway.answerPickedApproval(
            approval.id,
            scope: scope,
            ids: ids,
          ),
        ),
      ),
    // The same card as in the Inbox; an answer in either place removes both.
    for (final review in row.reviews)
      Padding(
        key: ValueKey('review:${review.id}'),
        padding: const EdgeInsets.only(top: 8),
        child: ReviewCard(
          key: ValueKey(review.id),
          review: review,
          gateway: _gateway,
          host: widget.host,
          held: _live.busy,
        ),
      ),
    if (row.reviews.isNotEmpty && _live.busy)
      const Padding(
        padding: EdgeInsets.only(top: 4),
        child: Text(heldCardLine),
      ),
  ];

  /// This conversation's pending approvals and reviews that none of [rows] takes.
  ChatRow _unheldCards(UiConversation conv, List<ChatRow> rows) {
    final taken = <String>{
      for (final row in rows) ...[
        for (final a in row.approvals) a.id,
        for (final r in row.reviews) r.id,
      ],
    };
    return ChatRow(
      approvals: [
        for (final ask in _asks)
          if (ask.approval case final a?
              when a.conversationId == conv.conversationId &&
                  !taken.contains(a.id))
            a,
      ],
      reviews: [
        for (final ask in _asks)
          if (ask.review case final r?
              when r.conversationId == conv.conversationId &&
                  !taken.contains(r.id))
            r,
      ],
    );
  }

  /// A surface's `openUrl` and a tapped message link ([openSurfaceLink]); one tear-off, so
  /// the surfaces keep their catalogs across rebuilds.
  Future<void> _openLink(Uri url) =>
      openSurfaceLink(context, widget.gateway, widget.host, url);

  @override
  Widget build(BuildContext context) {
    return SurfaceServices(
      gateway: widget.gateway,
      host: widget.host,
      openUrl: _openLink,
      child: MarkdownLinks(open: _openLink, child: _page(context)),
    );
  }

  Widget _page(BuildContext context) {
    final theme = Theme.of(context);
    final conv = _conv;
    if (_error case final error?) {
      return Center(
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: SelectableText(error, textAlign: TextAlign.center),
        ),
      );
    }
    if (conv == null) return const SizedBox.shrink();
    // At an earlier part of the conversation, what is being made now is not shown with it.
    final shownLive = conv.hasLater
        ? UiLive(
            busy: _live.busy,
            waiting: _live.waiting,
            failure: _live.failure,
            slots: _live.slots,
            agent: _live.agent,
            loaded: _live.loaded,
          )
        : _live;
    final overlaid = overlay(conv, shownLive, _asks);
    final tracks = surfaceTracks(conv);
    final timedReplies = _timedReplies(overlaid);
    final status = theme.textTheme.bodySmall;
    List<Widget> entries(List<FeedPart> parts, List<FeedPart> waiting) => [
      if (conv.canLoadEarlier)
        Center(
          key: const ValueKey('earlier'),
          child: TextButton(
            onPressed: _loading ? null : _loadEarlier,
            child: const Text('Show older messages'),
          ),
        ),
      for (final part in parts) ..._part(part, conv, tracks, timedReplies),
      if (conv.hasLater) ...[
        Center(
          key: const ValueKey('later'),
          child: TextButton(
            onPressed: _loading ? null : _loadLater,
            child: const Text('Show newer messages'),
          ),
        ),
        // What waits on the user and whose row is not held here (a call, a command's run,
        // a review) stays in the chat, below the button: it does not follow the last row
        // held.
        for (final part in waiting) ..._part(part, conv, tracks, timedReplies),
        ..._cards(_unheldCards(conv, overlaid)),
      ],
      if (shownLive.retryAtMs case final at?)
        Text(
          key: const ValueKey('retry'),
          'Retrying at ${DateFormat.Hms().format(DateTime.fromMillisecondsSinceEpoch(at))}',
          style: status?.copyWith(color: theme.colorScheme.onSurfaceVariant),
        ),
      // A run the user stopped (Stop: Durable's `aborted`) is no failure: a calm line.
      if (_live.failure case final failure? when isStopped(failure))
        Text(
          key: const ValueKey('stopped'),
          'Stopped.',
          style: status?.copyWith(color: theme.colorScheme.onSurfaceVariant),
        )
      else if (_live.failure case final failure? when failure != saidByRow)
        AgentContentFrame(
          key: const ValueKey('failure'),
          capped: false,
          child: SelectableText(
            'Last run failed: $failure',
            style: status?.copyWith(color: theme.colorScheme.error),
          ),
        ),
      // What was sent and is not in the transcript yet, in send order. A withdrawn one goes back to the composer
      // instead.
      for (final send in _live.waiting)
        if (send.state != UiWaitingState.returned)
          _WaitingBubble(
            key: ValueKey('waiting-${send.id}'),
            send: send,
            onTakeBack: () => _takeBack(conv.conversationId, send.id),
          ),
      // PiDroid's own button; the runtime's `pi.live` check decides whether there is anything
      // to retry.
      if (_live.failure != null && !_live.busy)
        Align(
          key: const ValueKey('retry-run'),
          alignment: AlignmentDirectional.centerStart,
          child: OutlinedButton(
            onPressed: _retrying ? null : () => _retry(conv.conversationId),
            child: const Text('Retry'),
          ),
        ),
    ];
    return UiSlotsBuilder(
      gateway: _gateway,
      conversationId: conv.conversationId,
      builder: (context, slots, live) {
        // Questions are marked before grouping, so a run's line counts them.
        final asking = slots?.askingTasks ?? const <String>[];
        final rows = [for (final row in overlaid) asked(row, asking)];
        // At an earlier part, a call the conversation does not hold here shows only what
        // waits on the user, in runs of its own.
        bool held(ChatRow row) => !conv.hasLater || row.item != null;
        final parts = groupSteps(
          rows.where(held).toList(),
          busy: !conv.hasLater && _live.busy,
        );
        final waiting = groupSteps(
          [
            for (final row in rows)
              if (!held(row) &&
                  (row.approvals.isNotEmpty || row.askingTasks.isNotEmpty))
                row,
          ],
          busy: _live.busy,
          before: 'later',
        );
        _keepOpen(conv, [...parts, ...waiting]);
        final feed = _feed(entries(parts, waiting), detached: conv.hasLater);
        _jumpWhenHeld(conv.conversationId);
        _revealTallCards(overlaid);
        return Column(
          children: [
            UiSlotRow(
              slots: slots,
              conversationId: conv.conversationId,
              live: live,
            ),
            Expanded(child: feed),
            if (conv.hasLater)
              Padding(
                padding: const EdgeInsets.symmetric(vertical: 4),
                child: FilledButton.tonalIcon(
                  onPressed: () => _gateway.showLatest().ignore(),
                  icon: const Icon(Icons.arrow_downward),
                  label: const Text('Jump to latest'),
                ),
              ),
          ],
        );
      },
    );
  }

  /// **Take back** on a waiting message: it returns to the composer, unless it has just been sent.
  Future<void> _takeBack(String conversationId, String sendId) async {
    String? problem;
    try {
      if (!await _gateway.takeBack(conversationId, sendId)) {
        problem = 'That message has already been sent.';
      }
    } catch (e) {
      problem = e is UiError ? e.message : "Couldn't take it back; try again.";
    }
    if (problem != null && mounted) {
      ScaffoldMessenger.maybeOf(context)
          ?.showSnackBar(SnackBar(content: Text(problem)));
    }
  }

  /// The keys of the assistant items that show their time: the last one with text in each
  /// reply, except the reply still being made.
  Set<String> _timedReplies(List<ChatRow> rows) {
    final keys = <String>{};
    String? last;
    for (final row in rows) {
      final item = row.item;
      if (item?.kind == UiItemKind.user) {
        if (last != null) keys.add(last);
        last = null;
      } else if (item?.kind == UiItemKind.assistant) {
        last = item!.key;
      }
    }
    if (last != null && !_live.busy) keys.add(last);
    return keys;
  }

  /// [entry] with its time under it, for a prompt and for a reply in [timedReplies]. The time
  /// is the runtime's report, drawn as a date, so it cannot word anything. Every prompt and
  /// reply is wrapped, timed or not, so a row keeps its state when its time appears.
  Widget _timed(ChatRow row, Widget entry, Set<String> timedReplies) {
    final item = row.item;
    final alignment = switch (item?.kind) {
      UiItemKind.user => AlignmentDirectional.centerEnd,
      UiItemKind.assistant => AlignmentDirectional.centerStart,
      _ => null,
    };
    if (item == null || alignment == null) return entry;
    final timed =
        item.kind == UiItemKind.user || timedReplies.contains(item.key);
    return Column(
      key: entry.key,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        MatchTint(on: item.key == _tinted, child: entry),
        if (item.atMs case final atMs? when timed)
          ArrivalTime(atMs, alignment: alignment),
      ],
    );
  }

  /// The feed of [entries], oldest first, newest at the bottom; `detached`: newer ones exist
  /// than these.
  Widget _feed(List<Widget> entries, {required bool detached}) {
    _entries = entries;
    final ids = [for (final e in entries) _rowId(e)];
    if (_recenter || (_center != null && !ids.contains(_center))) {
      _recenter = false;
      // The newest built row that stays: the rows under it are the fewest to change slivers.
      // A later page goes in above **Show newer messages**, so no row from there on can be it.
      final later = ids.indexOf('later');
      final held = ids
          .take(later < 0 ? ids.length : later)
          .where(_canCentre)
          .toSet();
      final at = _scroll.rows().where((r) => held.contains(r.id)).firstOrNull;
      _center = at?.id;
      _scroll.centerAt(at?.up ?? 0);
    }
    _scroll.follow = !detached && !_paging;
    final split = _center == null ? entries.length : ids.indexOf(_center!) + 1;

    // Each row keeps its State as rows are added: its index shifts, its key does not
    // (api.flutter.dev `SliverChildBuilderDelegate.findChildIndexCallback`).
    final keys = [
      for (final (i, e) in entries.indexed) ValueKey(('row', e.key ?? i)),
    ];
    Widget row(int i) {
      final entry = entries[i];
      // No gap between a run's line and the rows under it.
      final gap = i == 0 || entry is StepRow && entry.underLine ? 0.0 : 8.0;
      return KeyedSubtree(
        key: keys[i],
        child: MetaData(
          metaData: FeedRow(ids[i]),
          child: Padding(
            padding: EdgeInsets.only(top: gap),
            child: entry,
          ),
        ),
      );
    }

    final list = CustomScrollView(
      controller: _scroll,
      reverse: true,
      center: _centerSliver,
      scrollCacheExtent: _cacheExtent == null
          ? null
          : ScrollCacheExtent.pixels(_cacheExtent!),
      slivers: [
        // Newer than the centre row: from it downwards.
        SliverPadding(
          padding: EdgeInsets.fromLTRB(12, 0, 12, _center == null ? 0 : 12),
          sliver: SliverList.builder(
            itemCount: entries.length - split,
            itemBuilder: (_, i) => row(split + i),
            findChildIndexCallback: (key) {
              final i = keys.indexWhere((k) => k == key);
              return i < split ? null : i - split;
            },
          ),
        ),
        // The centre row and those older: from it upwards.
        SliverPadding(
          key: _centerSliver,
          padding: EdgeInsets.fromLTRB(12, 12, 12, _center == null ? 12 : 0),
          sliver: SliverList.builder(
            itemCount: split,
            itemBuilder: (_, i) => row(split - 1 - i),
            findChildIndexCallback: (key) {
              final i = keys.indexWhere((k) => k == key);
              return i < 0 || i >= split ? null : split - 1 - i;
            },
          ),
        ),
      ],
    );
    void touched() {
      _untint();
      _scroll.touched();
    }

    return Listener(
      // A tap, a drag or a wheel ends the tint, and the hold on the feed's top edge.
      onPointerDown: (_) => touched(),
      onPointerSignal: (_) => touched(),
      child: list,
    );
  }
}

/// A done `render_ui` call: each surface it created, with its later updates ([surfaceTracks]),
/// or `Replaced below` for one a later call created again (`Removed` for one a later call
/// deleted, [InlineSurface]); then `Updated "<id>" above` for each surface it updated in place.
class _Surfaces extends StatelessWidget {
  const _Surfaces({
    super.key,
    required this.itemKey,
    required this.call,
    required this.tracks,
    required this.conversationId,
    required this.gateway,
    required this.inert,
  });

  /// See [InlineSurface.inert].
  final bool inert;

  /// The call's item key, which a track's `homeKey` names.
  final String itemKey;
  final ({
    List<Map<String, Object?>> messages,
    List<String> surfaceIds,
    List<String> updatedIds,
  })
  call;
  final Map<String, SurfaceTrack> tracks;
  final String conversationId;
  final Gateway gateway;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final note = theme.textTheme.bodySmall?.copyWith(
      color: theme.colorScheme.onSurfaceVariant,
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        for (final id in call.surfaceIds)
          if (tracks[id] case final track? when track.homeKey == itemKey)
            InlineSurface(
              key: ValueKey(id),
              surfaceId: id,
              renderId: track.renderId,
              messages: track.messages,
              conversationId: conversationId,
              gateway: gateway,
              inert: inert,
            )
          else
            Text('Replaced below', style: note),
        // The id is agent-written: inside the agent's frame.
        for (final id in call.updatedIds)
          AgentContentFrame(
            key: ValueKey('updated:$id'),
            capped: false,
            child: Text('Updated "$id" above', style: note),
          ),
      ],
    );
  }
}

class _UserBubble extends StatelessWidget {
  const _UserBubble({
    super.key,
    required this.text,
    this.origin,
    this.ext,
    this.skill,
    this.template,
  });

  final String text;

  /// `action` or `error` for a turn a surface made (its text is agent-written), `scheduled`
  /// for a reminder or action a schedule delivered, `extension` for a message extension [ext]
  /// sent; null for what the user typed.
  final String? origin;

  final String? ext;

  /// The skill the turn invoked from the composer (plan 2d Task 4): a `Skill: <name>` chip
  /// above the typed text; the skill's body is never in [text]. Runtime-reported, so the chip
  /// sits inside the agent box with the text.
  final String? skill;

  /// The prompt template the turn was sent with (plan 2f Task 3): a `Prompt: <name>` label
  /// above [text], which is the template's expansion; inside the agent box like the skill chip.
  final String? template;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    // PiDroid's own marker, outside the agent box: the text below was not typed by the user.
    final marker = switch (origin) {
      'action' => (Icons.touch_app_outlined, 'Action'),
      'error' => (Icons.error_outline, 'Surface error'),
      'scheduled' => (Icons.schedule, 'Scheduled'),
      'extension' => (Icons.extension_outlined, 'via ${ext ?? 'an extension'}'),
      _ => null,
    };
    return Align(
      alignment: AlignmentDirectional.centerEnd,
      child: ConstrainedBox(
        constraints: BoxConstraints(
          maxWidth: MediaQuery.sizeOf(context).width * 0.8,
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.end,
          children: [
            if (marker case (final icon, final label))
              Padding(
                key: const ValueKey('origin'),
                padding: const EdgeInsets.only(bottom: 2),
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Icon(icon, size: 14, color: scheme.onSurfaceVariant),
                    const SizedBox(width: 4),
                    Flexible(
                      child: Text(
                        label,
                        overflow: TextOverflow.ellipsis,
                        style: theme.textTheme.labelSmall?.copyWith(
                          color: scheme.onSurfaceVariant,
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            // Runtime-reported like every row: the bubble sits in the agent box too.
            AgentContentFrame(
              capped: false,
              child: DecoratedBox(
                decoration: BoxDecoration(
                  color: scheme.primaryContainer,
                  borderRadius: BorderRadius.circular(8),
                ),
                child: Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 12,
                    vertical: 8,
                  ),
                  child: skill == null && template == null
                      ? SafeMarkdown(text)
                      : Column(
                          mainAxisSize: MainAxisSize.min,
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Wrap(
                              spacing: 4,
                              runSpacing: 4,
                              children: [
                                if (template case final template?)
                                  Chip(
                                    key: const ValueKey('template'),
                                    avatar: const Icon(
                                      Icons.short_text,
                                      size: 16,
                                    ),
                                    label: Text(
                                      'Prompt: $template',
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                    ),
                                    visualDensity: VisualDensity.compact,
                                  ),
                                if (skill case final skill?)
                                  Chip(
                                    key: const ValueKey('skill'),
                                    avatar: const Icon(
                                      Icons.auto_awesome_outlined,
                                      size: 16,
                                    ),
                                    label: Text(
                                      'Skill: $skill',
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                    ),
                                    visualDensity: VisualDensity.compact,
                                  ),
                              ],
                            ),
                            if (text.isNotEmpty) ...[
                              const SizedBox(height: 4),
                              SafeMarkdown(text),
                            ],
                          ],
                        ),
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// A message the composer sent that is not in the transcript yet: the user's bubble, quietly marked, with **Take
/// back**. Its text is runtime-reported like every row; the mark and the button are PiDroid's own.
class _WaitingBubble extends StatelessWidget {
  const _WaitingBubble({
    super.key,
    required this.send,
    required this.onTakeBack,
  });

  final UiWaiting send;
  final VoidCallback onTakeBack;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final failed = send.state == UiWaitingState.notSent;
    final color = failed ? scheme.error : scheme.onSurfaceVariant;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        _UserBubble(
          text: [
            send.text,
            for (final name in send.attachments) '📎 $name',
          ].where((line) => line.isNotEmpty).join('\n\n'),
          skill: send.skill,
          template: send.template,
        ),
        Row(
          mainAxisAlignment: MainAxisAlignment.end,
          children: [
            Icon(
              failed ? Icons.error_outline : Icons.schedule,
              size: 14,
              color: color,
            ),
            const SizedBox(width: 4),
            Text(
              failed ? 'Not sent' : 'Waiting',
              style: theme.textTheme.labelSmall?.copyWith(color: color),
            ),
            TextButton(onPressed: onTakeBack, child: const Text('Take back')),
          ],
        ),
      ],
    );
  }
}

/// The `UiLive.failure` of a run whose row in the transcript says why it failed (Rust's ui feed).
const saidByRow = 'no_provider';

/// Whether a run failure (`UiLive.failure`: `<reason>[: <detail>]`) is a run the user stopped:
/// Durable's reason `aborted`.
bool isStopped(String failure) =>
    failure == 'aborted' || failure.startsWith('aborted: ');

/// An assistant entry's error when the user stopped it (`UiItem.error`, Rust's ui feed:
/// `stopReason` `aborted`).
const stoppedError = 'stopped';

class _Assistant extends StatelessWidget {
  const _Assistant({super.key, required this.text, this.error});

  final String text;
  final String? error;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    // The agent's words sit in the agent box, like Home's surfaces and every other feed row.
    return AgentContentFrame(
      capped: false,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (text.isNotEmpty) SafeMarkdown(text),
          // A reply the user stopped (Stop: the runtime's `stopped`) is no error: a calm line.
          if (error == stoppedError)
            Padding(
              padding: const EdgeInsets.only(top: 4),
              child: Text(
                'Stopped.',
                style: theme.textTheme.bodySmall?.copyWith(
                  color: theme.colorScheme.onSurfaceVariant,
                ),
              ),
            )
          else if (error case final error?)
            Padding(
              padding: const EdgeInsets.only(top: 4),
              child: SelectableText(
                error,
                style: theme.textTheme.bodySmall?.copyWith(
                  color: theme.colorScheme.error,
                ),
              ),
            ),
        ],
      ),
    );
  }
}
