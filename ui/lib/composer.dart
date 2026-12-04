// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import 'src/rust/ui/api/types.dart';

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
}

/// What the composer holds, owned by the shell (lifted state), so it outlives the composer
/// (which Settings hides) and tab switches.
class ComposerState {
  final TextEditingController text = TextEditingController();
  final ValueNotifier<List<StagedAttachment>> attachments = ValueNotifier(
    const [],
  );

  /// The skill chosen in the picker (plan 2d Task 4), sent with the text; null when none.
  final ValueNotifier<String?> skill = ValueNotifier(null);

  void dispose() {
    text.dispose();
    attachments.dispose();
    skill.dispose();
  }
}

/// The message box under Home, Inbox and Chat: text (system dictation included), an
/// **Attach** menu (the photo picker or the document picker), a removable chip per staged
/// file, and a **Skills** button (or `/` typed first in an empty field) that opens a picker of
/// the skills that are on; the chosen skill shows as a removable `Skill: <name>` chip and is
/// sent with the text (plan 2d Task 4, owner answer 6; v1's `/skill:<name>`).
///
/// Upstream (Flutter 3.50.1, the latest stable, checked 2026-12-04): Material's [InputChip]
/// ("a complex piece of information … in a compact form", deletable with [InputChip.onDeleted]
/// and [InputChip.deleteButtonTooltipMessage]; api.flutter.dev/flutter/material/InputChip-class.html)
/// for the chip, as the attachment chips already are, and [showModalBottomSheet] (which
/// completes with the value passed to `Navigator.pop`;
/// api.flutter.dev/flutter/material/showModalBottomSheet.html) for the picker.
class Composer extends StatefulWidget {
  const Composer({
    super.key,
    required this.state,
    required this.onSend,
    required this.onAttach,
    required this.skills,
  });

  final ComposerState state;

  /// Sends the text and files; the future may last as long as the turn. It completes when the
  /// input was admitted (whatever became of its run); it throws when nothing was admitted
  /// (the caller shows the error), and then the text and files are put back unless something
  /// new was composed meanwhile.
  final Future<void> Function(
    String text,
    List<StagedAttachment> attachments,
    String? skill,
  )
  onSend;

  /// The skills as Settings lists them; the picker offers those whose state is `on`.
  final Future<List<UiSkill>> Function() skills;

  /// Shows the photo picker ([media]) or the document picker and stages what was picked in
  /// [state].
  final Future<void> Function({required bool media}) onAttach;

  @override
  State<Composer> createState() => _ComposerWidgetState();
}

class _ComposerWidgetState extends State<Composer> {
  ComposerState get _state => widget.state;

  /// The field's text before its latest change: `/` opens the picker only when typed into an
  /// empty field.
  String _before = '';
  bool _picking = false;

  @override
  void initState() {
    super.initState();
    _before = _state.text.text;
    _state.text.addListener(_typed);
  }

  @override
  void didUpdateWidget(Composer old) {
    super.didUpdateWidget(old);
    if (!identical(old.state, widget.state)) {
      old.state.text.removeListener(_typed);
      _before = _state.text.text;
      _state.text.addListener(_typed);
    }
  }

  @override
  void dispose() {
    _state.text.removeListener(_typed);
    super.dispose();
  }

  void _typed() {
    final now = _state.text.text;
    final before = _before;
    _before = now;
    if (before.isEmpty && now == '/' && !_picking) _pickSkill(slash: true);
  }

  /// Shows the skills that are on in a bottom sheet and chooses the one tapped. Opened by `/`
  /// ([slash]), the `/` goes when a skill is chosen and stays when the sheet is dismissed.
  Future<void> _pickSkill({bool slash = false}) async {
    _picking = true;
    try {
      List<UiSkill> on;
      try {
        on = [
          for (final s in await widget.skills())
            if (s.state == 'on') s,
        ];
      } catch (_) {
        on = const [];
      }
      if (!mounted) return;
      final chosen = await showModalBottomSheet<String>(
        context: context,
        showDragHandle: true,
        isScrollControlled: true,
        useSafeArea: true,
        builder: (context) => _SkillPicker(skills: on),
      );
      if (chosen == null) return;
      _state.skill.value = chosen;
      if (slash && _state.text.text == '/') _state.text.clear();
    } finally {
      _picking = false;
    }
  }

  Future<void> _send() async {
    final text = _state.text.text.trim();
    final files = _state.attachments.value;
    final skill = _state.skill.value;
    if (text.isEmpty && files.isEmpty && skill == null) return;
    _state.text.clear();
    _state.attachments.value = const [];
    _state.skill.value = null;
    try {
      await widget.onSend(text, files, skill);
    } catch (_) {
      // Nothing was admitted: put it back for another try, unless something new is there.
      if (_state.text.text.isEmpty &&
          _state.attachments.value.isEmpty &&
          _state.skill.value == null) {
        _state.text.text = text;
        _state.attachments.value = files;
        _state.skill.value = skill;
      }
    }
  }

  void _remove(StagedAttachment a) => _state.attachments.value = [
    for (final f in _state.attachments.value)
      if (!identical(f, a)) f,
  ];

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.fromLTRB(4, 4, 4, 8),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          ValueListenableBuilder(
            valueListenable: _state.skill,
            builder: (context, skill, _) => skill == null
                ? const SizedBox.shrink()
                : Padding(
                    padding: const EdgeInsets.fromLTRB(8, 0, 8, 4),
                    child: Align(
                      alignment: AlignmentDirectional.centerStart,
                      child: InputChip(
                        avatar: const Icon(Icons.auto_awesome_outlined),
                        label: Text(
                          'Skill: $skill',
                          overflow: TextOverflow.ellipsis,
                        ),
                        deleteButtonTooltipMessage: 'Remove skill',
                        onDeleted: () => _state.skill.value = null,
                      ),
                    ),
                  ),
          ),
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
                                avatar: const Icon(Icons.attach_file),
                                label: Text(
                                  f.name,
                                  overflow: TextOverflow.ellipsis,
                                ),
                                onDeleted: () => _remove(f),
                              ),
                          ],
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
              IconButton(
                tooltip: 'Skills',
                icon: const Icon(Icons.auto_awesome_outlined),
                onPressed: _pickSkill,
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

/// The picker's sheet: `Use a skill`, then one row per skill that is on (name and description
/// as plain single-line text: they come from skill files), or a note when none is.
class _SkillPicker extends StatelessWidget {
  const _SkillPicker({required this.skills});

  final List<UiSkill> skills;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(24, 0, 24, 8),
          child: Text('Use a skill', style: theme.textTheme.titleMedium),
        ),
        if (skills.isEmpty)
          const Padding(
            padding: EdgeInsets.fromLTRB(24, 8, 24, 24),
            child: Text('No skills are on. Review them in Settings → Skills.'),
          )
        else
          Flexible(
            child: ListView(
              shrinkWrap: true,
              children: [
                for (final s in skills)
                  ListTile(
                    title: Text(
                      s.name,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                    subtitle: Text(
                      s.description,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                    ),
                    onTap: () => Navigator.of(context).pop(s.name),
                  ),
              ],
            ),
          ),
      ],
    );
  }
}
