import 'dart:async';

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

/// The search of message text behind the list's search box ([Gateway.searchConversations]):
/// it starts once the query has [minChars] characters and typing has paused for [pause], and
/// only the answer to the latest query is kept.
class ConversationSearch extends ChangeNotifier {
  ConversationSearch(this._gateway);

  static const minChars = 2;
  static const pause = Duration(milliseconds: 300);

  final Gateway _gateway;
  Timer? _timer;
  int _latest = 0;
  bool _disposed = false;
  bool _running = false;

  TextSearch state = TextSearch.off;

  /// The answer, while [state] is [TextSearch.done].
  UiConversationSearch? found;

  void query(String query) {
    final text = query.trim();
    _timer?.cancel();
    final mine = ++_latest;
    found = null;
    if (text.length < minChars) {
      state = TextSearch.off;
      _stop();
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

  /// Ends a search nobody waits for: a newer one, here an empty one, stops it.
  void _stop() {
    if (!_running) return;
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
  const SearchExcerpt(this.hit, {super.key, required this.words});

  final UiConversationHit hit;
  final List<String> words;

  /// The most text kept before the first match, so that two lines reach it.
  static const _lead = 30;

  @override
  Widget build(BuildContext context) {
    final text = hit.excerpt;
    final matches = [for (final w in words) ..._pattern(w).allMatches(text)]
      ..sort((a, b) => a.start.compareTo(b.start));
    var cut = 0;
    if (matches.isNotEmpty && matches.first.start > _lead) {
      final space = text.indexOf(' ', matches.first.start - _lead);
      cut = space >= 0 && space < matches.first.start ? space + 1 : 0;
    }
    final spans = <TextSpan>[
      TextSpan(text: hit.who == 'user' ? 'You: ' : 'Assistant: '),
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
