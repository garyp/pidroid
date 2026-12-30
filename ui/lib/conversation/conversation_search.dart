import 'dart:async';
import 'dart:math';

import 'package:material_ui/material_ui.dart';

import '../agent_frame.dart';
import '../gateway/gateway.dart';
import '../src/rust/ui/api/types.dart';

/// The words of a search [query]: a conversation matches when its title, or one of its
/// messages, holds every one of them.
List<String> searchWords(String query) =>
    query.split(RegExp(r'\s+')).where((w) => w.isNotEmpty).toList();

/// [word] as it is searched for: literal, case ignored.
RegExp _pattern(String word) =>
    RegExp(RegExp.escape(word), caseSensitive: false, unicode: true);

bool titleMatches(String title, List<String> words) =>
    words.every((w) => _pattern(w).hasMatch(title));

/// Where the search of message text stands for the current query.
enum TextSearch { off, searching, done, failed }

/// A conversation's matches older than its hit, as far as they have been read.
class OtherMatches {
  bool open = false;
  bool loading = false;
  bool failed = false;

  /// Some page has been read.
  bool read = false;
  final matches = <UiConversationMatch>[];

  /// The entry id the next page is read from, while there is one.
  String? next;

  /// Every one of them is in [matches].
  bool get complete => read && next == null;
}

/// The search of message text behind the list's search box ([Gateway.searchConversations]):
/// it starts once there is a query and typing has paused for [pause], and only the answer to
/// the latest query is kept.
class ConversationSearch extends ChangeNotifier {
  ConversationSearch(this._gateway);

  static const pause = Duration(milliseconds: 300);

  final Gateway _gateway;
  Timer? _timer;
  int _latest = 0;
  bool _disposed = false;
  bool _running = false;
  String _text = '';
  final _others = <String, OtherMatches>{};

  TextSearch state = TextSearch.off;

  /// The answer, while [state] is [TextSearch.done].
  UiConversationSearch? found;

  void query(String query) {
    final text = query.trim();
    _timer?.cancel();
    final mine = ++_latest;
    _stop();
    found = null;
    _others.clear();
    _text = text;
    if (text.isEmpty) {
      state = TextSearch.off;
    } else {
      state = TextSearch.searching;
      _timer = Timer(pause, () => _search(text, mine));
    }
    notifyListeners();
  }

  Future<void> _search(String text, int mine) async {
    UiConversationSearch? answer;
    _running = true;
    try {
      answer = await _gateway.searchConversations(text);
    } catch (_) {}
    if (mine == _latest) _running = false;
    if (_disposed || mine != _latest) return;
    found = answer;
    state = answer == null ? TextSearch.failed : TextSearch.done;
    notifyListeners();
  }

  /// What has been read of conversation [id]'s other matches, once it has been asked for.
  OtherMatches? others(String id) => _others[id];

  /// Opens or closes [hit]'s other matches, reading the first page the first time.
  void toggle(UiConversationHit hit) {
    final others = _others.putIfAbsent(hit.id, OtherMatches.new);
    others.open = !others.open;
    // A title match's line can have nothing older than the hit it already holds.
    if (others.open && !others.read && (hit.others > 0 || hit.uncounted)) {
      readMore(hit);
    } else {
      notifyListeners();
    }
  }

  /// Reads the next page of [hit]'s other matches.
  Future<void> readMore(UiConversationHit hit) async {
    final others = _others[hit.id];
    if (others == null || others.loading) return;
    final mine = _latest;
    others
      ..loading = true
      ..failed = false;
    notifyListeners();
    UiConversationMatches? page;
    try {
      page = await _gateway.searchConversation(
        _text,
        hit.id,
        others.next ?? hit.entryId,
      );
    } catch (_) {}
    if (_disposed || mine != _latest) return;
    others.loading = false;
    if (page == null) {
      others.failed = true;
    } else {
      others
        ..read = true
        ..next = page.next
        ..matches.addAll(page.matches);
    }
    notifyListeners();
  }

  /// Ends a search nobody waits for: a newer one, here an empty one, stops it.
  void _stop() {
    if (!_running && !_others.values.any((o) => o.loading)) return;
    _running = false;
    _gateway.searchConversations('').ignore();
  }

  @override
  void dispose() {
    _stop();
    _disposed = true;
    _timer?.cancel();
    super.dispose();
  }
}

/// The message that matched, under its conversation's title: who said it, then up to two
/// lines of it with the query's [words] in bold. The text is the conversation's (F14): plain,
/// in an [AgentContentFrame]; the bold is this widget's own, over the words it finds there.
class SearchExcerpt extends StatelessWidget {
  const SearchExcerpt({
    super.key,
    required this.who,
    required this.excerpt,
    required this.words,
  });

  /// `user` or `assistant`.
  final String who;
  final String excerpt;
  final List<String> words;

  /// The most text kept before the first match, so that two lines reach it.
  static const _lead = 30;

  @override
  Widget build(BuildContext context) {
    final text = excerpt;
    final matches = [for (final w in words) ..._pattern(w).allMatches(text)]
      ..sort((a, b) => a.start.compareTo(b.start));
    var cut = 0;
    if (matches.isNotEmpty && matches.first.start > _lead) {
      final space = text.indexOf(' ', matches.first.start - _lead);
      cut = space >= 0 && space < matches.first.start ? space + 1 : 0;
    }
    final spans = <TextSpan>[
      TextSpan(text: who == 'user' ? 'You: ' : 'Assistant: '),
      if (cut > 0) const TextSpan(text: '…'),
    ];
    var at = cut;
    for (final m in matches) {
      if (m.end <= at) continue;
      final start = m.start < at ? at : m.start;
      spans
        ..add(TextSpan(text: text.substring(at, start)))
        ..add(
          TextSpan(
            text: text.substring(start, m.end),
            style: const TextStyle(fontWeight: FontWeight.bold),
          ),
        );
      at = m.end;
    }
    spans.add(TextSpan(text: text.substring(at)));
    return Padding(
      padding: const EdgeInsets.only(top: 2),
      child: AgentContentFrame(
        capped: false,
        child: Text.rich(
          TextSpan(children: spans),
          maxLines: 2,
          overflow: TextOverflow.ellipsis,
        ),
      ),
    );
  }
}

/// What goes under [hit]'s row when it has matches the row does not show: the line that says
/// how many and, opened, their excerpts, newest first, each handed to [onTap] by its entry id.
///
/// A [titled] row (found by its title) shows none itself, so its line counts them all and the
/// opened list starts with [hit]'s own.
List<Widget> otherMatchRows(
  ConversationSearch search,
  UiConversationHit hit, {
  required List<String> words,
  required void Function(String entryId) onTap,
  bool titled = false,
}) {
  if (!titled && hit.others == 0 && !hit.uncounted) return const [];
  final others = search.others(hit.id);
  final open = others?.open ?? false;
  final complete = others?.complete ?? false;
  final loaded = others?.matches ?? const <UiConversationMatch>[];
  final shown = [
    if (titled && hit.excerpt.isNotEmpty)
      UiConversationMatch(
        who: hit.who,
        excerpt: hit.excerpt,
        entryId: hit.entryId,
      ),
    ...loaded,
  ];
  // Those of [shown] that [hit.others] does not count.
  final own = shown.length - loaded.length;
  final count =
      own + (complete ? loaded.length : max(hit.others, loaded.length));
  final uncounted = hit.uncounted && !complete;
  final number = '$count${uncounted ? '+' : ''}';
  final noun = count == 1 && !uncounted ? 'match' : 'matches';
  final label = count == 0
      ? switch ((titled, uncounted)) {
          (true, true) => 'Look for matches in messages',
          (true, false) => 'No matches in messages',
          (false, true) => 'Look for earlier matches',
          (false, false) => 'No earlier matches',
        }
      : titled
      ? '$number $noun in messages'
      : '$number more $noun';
  Widget button(String text, VoidCallback onPressed, {IconData? icon}) =>
      Padding(
        padding: const EdgeInsets.symmetric(horizontal: 4),
        child: Align(
          alignment: AlignmentDirectional.centerStart,
          child: TextButton.icon(
            onPressed: onPressed,
            icon: icon == null ? null : Icon(icon),
            label: Text(text),
          ),
        ),
      );
  Widget line(String text) => Padding(
    padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
    child: Text(text),
  );
  return [
    button(
      label,
      () => search.toggle(hit),
      icon: open ? Icons.expand_less : Icons.expand_more,
    ),
    if (others != null && open) ...[
      for (final m in shown)
        ListTile(
          key: ValueKey('${hit.id}:${m.entryId}'),
          contentPadding: const EdgeInsets.only(left: 32, right: 16),
          dense: true,
          title: SearchExcerpt(who: m.who, excerpt: m.excerpt, words: words),
          onTap: () => onTap(m.entryId),
        ),
      if (others.loading) line('Searching…'),
      if (others.failed) ...[
        line("Couldn't search this conversation."),
        button('Try again', () => search.readMore(hit)),
      ] else if (!others.loading && others.next != null) ...[
        if (shown.isEmpty) line('None found so far.'),
        button('Show more', () => search.readMore(hit)),
      ],
    ],
  ];
}
