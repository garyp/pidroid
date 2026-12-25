import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import 'composer.dart';
import 'gateway/gateway.dart';
import 'src/rust/ui/api/types.dart';

/// Each conversation's draft, shown from and written to Rust's store, so it outlives the
/// process. The draft written while no conversation is shown (before Rust's first push, or
/// before the first send creates one) is [of] `null`; it is stored once a conversation takes it
/// over ([adopt]).
class ComposerDrafts {
  ComposerDrafts(this._gateway);

  final Gateway _gateway;
  final _drafts = <String, _Draft>{};
  late _Draft _unassigned = _Draft(_gateway);

  /// Conversation [id]'s draft: the stored one once it has been read, empty until then.
  ComposerState of(String? id) {
    if (id == null) return _unassigned.state;
    return (_drafts.putIfAbsent(id, () => _Draft(_gateway, id))..read()).state;
  }

  /// [draft] becomes conversation [id]'s, unless [id] already has one. A draft nothing was ever
  /// written in stays where it is.
  void adopt(ComposerState draft, String id) {
    if (_drafts.containsKey(id)) return;
    if (identical(draft, _unassigned.state)) {
      if (!_unassigned.written && !draft.running.value) return;
      final moved = _unassigned..assign(id);
      _unassigned = _Draft(_gateway);
      _drafts[id] = moved;
      return;
    }
    final old = _drafts.entries
        .where((e) => identical(e.value.state, draft))
        .firstOrNull;
    if (old == null) return;
    _drafts.remove(old.key);
    _drafts[id] = old.value..assign(id);
  }

  void dispose() {
    _unassigned.dispose();
    for (final d in _drafts.values) {
      d.dispose();
    }
  }
}

/// One draft and its stored copy. Nothing is written until the stored draft has been read, and
/// what was composed by then is added to it, so neither is lost. Writes run one at a time,
/// each with the latest value.
class _Draft {
  _Draft(this._gateway, [this._id]) {
    state.text.addListener(_changed);
    state.attachments.addListener(_changed);
    state.skill.addListener(_changed);
    state.template.addListener(_changed);
    state.templateHint.addListener(_changed);
  }

  final Gateway _gateway;
  final state = ComposerState();
  String? _id;

  /// Something was composed here at some time.
  bool written = false;

  bool _reading = false;
  bool _read = false;
  bool _applying = false;
  bool _writing = false;
  bool _disposed = false;

  /// The stored value as last read or written, and the value still to write.
  String _stored = _key(_empty);
  UiDraft? _next;

  static const _empty = UiDraft(text: '', attachments: []);

  static String _key(UiDraft d) => jsonEncode([
    d.text,
    [
      for (final a in d.attachments) [a.name, a.vfsPath, a.mime],
    ],
    d.skill,
    d.template,
    d.templateHint,
  ]);

  UiDraft _value() => UiDraft(
    text: state.text.text,
    attachments: [
      for (final a in state.attachments.value)
        UiDraftAttachment(name: a.name, vfsPath: a.vfsPath, mime: a.mime),
    ],
    skill: state.skill.value,
    template: state.template.value,
    templateHint: state.templateHint.value,
  );

  void assign(String id) {
    _id = id;
    read();
  }

  /// Reads the stored draft, once; a failed read is tried again at the next call.
  Future<void> read() async {
    final id = _id;
    if (id == null || _read || _reading) return;
    _reading = true;
    try {
      final stored = await _gateway.composerDraft(id);
      if (_disposed) return;
      _read = true;
      if (stored != null) {
        _stored = _key(stored);
        _add(stored);
      }
      _changed();
    } catch (e) {
      if (kDebugMode) debugPrint('PidroidUi draft read: $e');
    } finally {
      _reading = false;
    }
  }

  /// Puts [stored] under what was composed before it arrived.
  void _add(UiDraft stored) {
    _applying = true;
    final text = state.text.text;
    // A lone `/` only opens the sheet; restored into the field, it would open it unasked.
    final before = stored.text == '/' ? '' : stored.text;
    final joined = text.isEmpty || text == before
        ? before
        : before.isEmpty
        ? text
        : '$before\n$text';
    if (joined != text) {
      state.text.value = TextEditingValue(
        text: joined,
        selection: TextSelection.collapsed(offset: joined.length),
      );
    }
    final staged = {for (final a in state.attachments.value) a.vfsPath};
    state.attachments.value = [
      for (final a in stored.attachments)
        if (!staged.contains(a.vfsPath))
          StagedAttachment(name: a.name, vfsPath: a.vfsPath, mime: a.mime),
      ...state.attachments.value,
    ];
    state.skill.value ??= stored.skill;
    if (state.template.value == null) {
      state.templateHint.value = stored.templateHint;
      state.template.value = stored.template;
    }
    _applying = false;
  }

  void _changed() {
    if (_applying || _disposed) return;
    final value = _value();
    final key = _key(value);
    if (key != _key(_empty)) written = true;
    if (!_read) {
      // A read that failed is tried again, now that there is something to keep.
      if (written) read();
      return;
    }
    if (key == _stored) return;
    _stored = key;
    _next = value;
    _write();
  }

  Future<void> _write() async {
    if (_writing) return;
    _writing = true;
    while (_next != null) {
      final value = _next!;
      _next = null;
      try {
        await _gateway.saveComposerDraft(_id!, value);
      } catch (e) {
        // Not stored: the next change writes, whatever it is.
        _stored = '';
        if (kDebugMode) debugPrint('PidroidUi draft write: $e');
      }
    }
    _writing = false;
  }

  void dispose() {
    _disposed = true;
    state.dispose();
  }
}
