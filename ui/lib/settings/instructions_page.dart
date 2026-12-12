import 'dart:convert';

// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../gateway/gateway.dart';
import '../src/rust/ui/api.dart';
import 'settings_page.dart';

/// The most UTF-8 bytes of instructions Rust accepts (`MAX_INSTRUCTIONS_BYTES`, 32 KiB).
const maxInstructionsBytes = 32 * 1024;

/// Settings → Instructions: the user's standing instructions, which PiDroid adds to every
/// request. Only this page writes them (F1): the agent can read them but has no way to change
/// them. The text is the user's own, so it is shown in a plain field. **Save** is enabled once
/// the stored text has loaded, so a failed load never overwrites it with an empty field.
class InstructionsPage extends StatefulWidget {
  const InstructionsPage({super.key, required this.gateway});

  final Gateway gateway;

  @override
  State<InstructionsPage> createState() => _InstructionsPageState();
}

class _InstructionsPageState extends State<InstructionsPage> {
  final _text = TextEditingController();
  bool _loaded = false;
  bool _busy = false;
  bool _loading = true;

  /// Why the last load failed; shown with **Retry**.
  String? _loadError;
  String? _error;
  String? _saved;

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  /// Loads the stored text; [_loading] is set by the caller ([initState], [_retry]).
  Future<void> _load() async {
    try {
      final text = await widget.gateway.instructions();
      if (!mounted) return;
      setState(() {
        _text.text = text;
        _loaded = true;
      });
    } on UiError catch (e) {
      if (mounted) setState(() => _loadError = e.message);
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  void _retry() {
    if (_loading) return;
    setState(() {
      _loading = true;
      _loadError = null;
    });
    _load();
  }

  Future<void> _save() async {
    if (_busy || !_loaded) return;
    final text = _text.text;
    if (utf8.encode(text).length > maxInstructionsBytes) {
      setState(() {
        _error = 'Too long (at most 32 KiB).';
        _saved = null;
      });
      return;
    }
    setState(() {
      _busy = true;
      _error = null;
      _saved = null;
    });
    try {
      await widget.gateway.setInstructions(text);
      if (mounted) setState(() => _saved = 'Instructions saved.');
    } on UiError catch (e) {
      if (mounted) setState(() => _error = e.message);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) => SectionScaffold(
    title: 'Instructions',
    body: ListView(
      padding: const EdgeInsets.all(16),
      children: [
        const Text(
          'PiDroid follows these in every conversation, unless a request in the '
          'conversation says otherwise. Only you can change them.',
        ),
        const SizedBox(height: 12),
        TextField(
          controller: _text,
          enabled: _loaded,
          // "Saved" describes the text as it was saved, not as it is being edited.
          onChanged: (_) {
            if (_saved != null) setState(() => _saved = null);
          },
          // Long text scrolls inside the field, keeping Save in view.
          minLines: 8,
          maxLines: 16,
          decoration: const InputDecoration(
            labelText: 'Standing instructions',
            hintText: 'For example: Answer in French.',
            border: OutlineInputBorder(),
          ),
        ),
        const SizedBox(height: 12),
        Align(
          alignment: AlignmentDirectional.centerEnd,
          child: FilledButton(
            onPressed: _busy || !_loaded ? null : _save,
            child: const Text('Save'),
          ),
        ),
        if (_loadError case final error?) ...[
          ErrorLine(error),
          Align(
            alignment: AlignmentDirectional.centerStart,
            child: TextButton(
              onPressed: _loading ? null : _retry,
              child: const Text('Retry'),
            ),
          ),
        ],
        if (_saved case final saved?) Text(saved),
        if (_error case final error?) ErrorLine(error),
      ],
    ),
  );
}
