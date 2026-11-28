// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

/// A file imported into `/inbox/attachments/` and waiting for Send: [name] is the sanitized
/// name Rust gave it (the last segment of [vfsPath]), [mime] the picker's type.
class StagedAttachment {
  const StagedAttachment({
    required this.name,
    required this.vfsPath,
    required this.mime,
  });

  final String name;
  final String vfsPath;
  final String mime;

  /// HEIC/HEIF or AVIF, which PiDroid cannot convert on this device yet (Task 11b: refused by
  /// the isolated converter); the agent gets the file's path, not the picture.
  bool get unconvertible {
    const types = {'image/heic', 'image/heif', 'image/avif'};
    final ext = name.contains('.') ? name.split('.').last.toLowerCase() : '';
    return types.any(mime.toLowerCase().startsWith) ||
        const {'heic', 'heif', 'avif'}.contains(ext);
  }
}

/// What the composer holds, owned by the shell (lifted state), so it outlives the composer
/// (which Settings hides) and tab switches.
class ComposerState {
  final TextEditingController text = TextEditingController();
  final ValueNotifier<List<StagedAttachment>> attachments = ValueNotifier(
    const [],
  );

  void dispose() {
    text.dispose();
    attachments.dispose();
  }
}

/// The message box under Home, Inbox and Chat: text (system dictation included), an
/// **Attach** menu (the photo picker or the document picker) and a removable chip per staged
/// file.
class Composer extends StatefulWidget {
  const Composer({
    super.key,
    required this.state,
    required this.onSend,
    required this.onAttach,
  });

  final ComposerState state;

  /// Sends the text and files; the future may last as long as the turn. It completes when the
  /// input was admitted (whatever became of its run); it throws when nothing was admitted
  /// (the caller shows the error), and then the text and files are put back unless something
  /// new was composed meanwhile.
  final Future<void> Function(String text, List<StagedAttachment> attachments)
  onSend;

  /// Shows the photo picker ([media]) or the document picker and stages what was picked in
  /// [state].
  final Future<void> Function({required bool media}) onAttach;

  @override
  State<Composer> createState() => _ComposerWidgetState();
}

class _ComposerWidgetState extends State<Composer> {
  ComposerState get _state => widget.state;

  Future<void> _send() async {
    final text = _state.text.text.trim();
    final files = _state.attachments.value;
    if (text.isEmpty && files.isEmpty) return;
    _state.text.clear();
    _state.attachments.value = const [];
    try {
      await widget.onSend(text, files);
    } catch (_) {
      // Nothing was admitted: put it back for another try, unless something new is there.
      if (_state.text.text.isEmpty && _state.attachments.value.isEmpty) {
        _state.text.text = text;
        _state.attachments.value = files;
      }
    }
  }

  void _remove(StagedAttachment a) => _state.attachments.value = [
    for (final f in _state.attachments.value)
      if (!identical(f, a)) f,
  ];

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Padding(
      padding: const EdgeInsets.fromLTRB(4, 4, 4, 8),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          ValueListenableBuilder(
            valueListenable: _state.attachments,
            builder: (context, files, _) => files.isEmpty
                ? const SizedBox.shrink()
                : Padding(
                    padding: const EdgeInsets.fromLTRB(8, 0, 8, 4),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Wrap(
                          spacing: 8,
                          runSpacing: 4,
                          children: [
                            for (final f in files)
                              InputChip(
                                avatar: Icon(
                                  f.unconvertible
                                      ? Icons.warning_amber
                                      : Icons.attach_file,
                                  color: f.unconvertible
                                      ? theme.colorScheme.error
                                      : null,
                                ),
                                label: Text(
                                  f.name,
                                  overflow: TextOverflow.ellipsis,
                                ),
                                onDeleted: () => _remove(f),
                              ),
                          ],
                        ),
                        if (files.any((f) => f.unconvertible))
                          Padding(
                            padding: const EdgeInsets.only(top: 4),
                            child: Text(
                              'PiDroid cannot convert HEIC or AVIF photos on this '
                              'device: the agent gets the file, not the picture.',
                              style: theme.textTheme.bodySmall?.copyWith(
                                color: theme.colorScheme.error,
                              ),
                            ),
                          ),
                      ],
                    ),
                  ),
          ),
          Row(
            children: [
              MenuAnchor(
                menuChildren: [
                  MenuItemButton(
                    leadingIcon: const Icon(Icons.photo_library_outlined),
                    onPressed: () => widget.onAttach(media: true),
                    child: const Text('Photos and videos'),
                  ),
                  MenuItemButton(
                    leadingIcon: const Icon(Icons.description_outlined),
                    onPressed: () => widget.onAttach(media: false),
                    child: const Text('Files'),
                  ),
                ],
                builder: (context, controller, _) => IconButton(
                  tooltip: 'Attach',
                  icon: const Icon(Icons.attach_file),
                  onPressed: () => controller.isOpen
                      ? controller.close()
                      : controller.open(),
                ),
              ),
              Expanded(
                child: TextField(
                  controller: _state.text,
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
        ],
      ),
    );
  }
}
