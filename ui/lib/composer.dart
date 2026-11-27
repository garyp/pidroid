// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

/// The message box under Home, Inbox and Chat: text only in 1c (system dictation included).
class Composer extends StatefulWidget {
  const Composer({super.key, required this.onSend});

  /// Sends the text; the future may last as long as the turn. If it throws, the text is put
  /// back unless something new was typed meanwhile (the caller shows the error).
  final Future<void> Function(String) onSend;

  @override
  State<Composer> createState() => _ComposerState();
}

class _ComposerState extends State<Composer> {
  final _controller = TextEditingController();

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  Future<void> _send() async {
    final text = _controller.text.trim();
    if (text.isEmpty) return;
    _controller.clear();
    try {
      await widget.onSend(text);
    } catch (_) {
      // The caller reports the error; keep the text for another try.
      if (mounted && _controller.text.isEmpty) _controller.text = text;
    }
  }

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.fromLTRB(12, 4, 4, 8),
    child: Row(
      children: [
        Expanded(
          child: TextField(
            controller: _controller,
            minLines: 1,
            maxLines: 5,
            textCapitalization: TextCapitalization.sentences,
            decoration: const InputDecoration(
              hintText: 'Message PiDroid',
              border: OutlineInputBorder(),
              isDense: true,
            ),
          ),
        ),
        IconButton(
          tooltip: 'Send',
          icon: const Icon(Icons.send),
          onPressed: _send,
        ),
      ],
    ),
  );
}
