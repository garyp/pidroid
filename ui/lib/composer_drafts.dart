import 'composer.dart';

/// Each conversation's draft, kept for the session. The draft written while no conversation is
/// shown (before Rust's first push, or before the first send creates one) is [of] `null`.
class ComposerDrafts {
  final _drafts = <String, ComposerState>{};
  ComposerState _unassigned = ComposerState();

  /// Conversation [id]'s draft, empty until written.
  ComposerState of(String? id) =>
      id == null ? _unassigned : _drafts.putIfAbsent(id, ComposerState.new);

  /// [draft] becomes conversation [id]'s, unless [id] already has one.
  void adopt(ComposerState draft, String id) {
    if (_drafts.containsKey(id)) return;
    _drafts.removeWhere((_, d) => identical(d, draft));
    if (identical(draft, _unassigned)) _unassigned = ComposerState();
    _drafts[id] = draft;
  }

  void dispose() {
    _unassigned.dispose();
    for (final d in _drafts.values) {
      d.dispose();
    }
  }
}
