import 'package:material_ui/material_ui.dart';

import 'agent_frame.dart';
import 'src/rust/ui/api.dart' show UiError;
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

/// The extensions the runtime sends as images (runtime-js/src/core/attachments).
const _imageExtensions = {
  'png',
  'jpg',
  'jpeg',
  'gif',
  'webp',
  'bmp',
  'heic',
  'heif',
  'avif',
};

/// Whether [f] reaches the model as an image: by its extension, else by the picker's type of
/// one of the same kinds (the runtime reads such a file's first bytes).
bool _sentAsImage(StagedAttachment f) {
  final extension = f.name.split('.').last.toLowerCase();
  final mime = f.mime.toLowerCase();
  return _imageExtensions.contains(extension) ||
      (mime.startsWith('image/') &&
          _imageExtensions.contains(mime.substring('image/'.length)));
}

/// One conversation's draft and send state. The shell owns one per conversation
/// ([ComposerDrafts] in composer_drafts.dart), so each outlives the composer (which Settings
/// hides), tab switches and conversation switches.
class ComposerState {
  final TextEditingController text = TextEditingController();
  final ValueNotifier<List<StagedAttachment>> attachments = ValueNotifier(
    const [],
  );

  /// The picks whose files are still being added: Send waits for them.
  final ValueNotifier<int> adding = ValueNotifier(0);

  /// The skill chosen in the picker, sent with the text; null when none.
  final ValueNotifier<String?> skill = ValueNotifier(null);

  /// The prompt template chosen in the `/` sheet, sent with the text (its
  /// arguments); null when none.
  final ValueNotifier<String?> template = ValueNotifier(null);

  /// The chosen template's argument hint, shown as the field's hint text; null for the default.
  final ValueNotifier<String?> templateHint = ValueNotifier(null);

  /// The sends whose turns are running (their `onSend` futures have not completed): **Stop** shows beside Send
  /// while there are any. Here, so a tab switch (Settings hides the composer) keeps it.
  final ValueNotifier<int> sending = ValueNotifier(0);

  /// What a message handed back to the composer had that the composer cannot hold too, until the next send or
  /// dismissal.
  final ValueNotifier<String?> notice = ValueNotifier(null);

  /// A Stop asked for and not yet answered: the button is disabled meanwhile.
  final ValueNotifier<bool> stopping = ValueNotifier(false);

  /// How often **Stop** was asked for here: a send running when it was is not reported as a failure however it
  /// then ends (a discarded runtime throws, reported as `Stopped.`).
  int stops = 0;

  /// Puts messages that were not sent back into the draft, before what it holds: their texts in order, all their
  /// files, and the earliest skill and prompt ([notice] names any other).
  void putBack(
    List<
      ({
        String text,
        List<StagedAttachment> attachments,
        String? skill,
        String? template,
        String? templateHint,
      })
    >
    messages,
  ) {
    final skills = [for (final m in messages) ?m.skill, ?skill.value];
    final templates = [
      for (final m in messages)
        if (m.template case final t?) (t, m.templateHint),
      if (template.value case final t?) (t, templateHint.value),
    ];
    final joined = [
      for (final m in messages)
        if (m.text.isNotEmpty) m.text,
      if (text.text.isNotEmpty) text.text,
    ].join('\n\n');
    if (joined != text.text) {
      text.value = TextEditingValue(
        text: joined,
        selection: TextSelection.collapsed(offset: joined.length),
      );
    }
    final seen = <String>{};
    attachments.value = [
      for (final m in messages) ...m.attachments,
      ...attachments.value,
    ].where((a) => seen.add(a.vfsPath)).toList();
    final dropped = <String>[];
    if (skills.isNotEmpty) {
      skill.value = skills.first;
      dropped.addAll({
        for (final s in skills)
          if (s != skills.first) 'the skill $s',
      });
    }
    if (templates.isNotEmpty) {
      final (first, hint) = templates.first;
      templateHint.value = hint;
      template.value = first;
      dropped.addAll({
        for (final (t, _) in templates)
          if (t != first) 'the prompt $t',
      });
    }
    if (dropped.isNotEmpty) {
      notice.value =
          'Also had ${dropped.join(' and ')}. Add ${dropped.length == 1 ? 'it' : 'them'} again if you still want '
          '${dropped.length == 1 ? 'it' : 'them'}.';
    }
  }

  void dispose() {
    adding.dispose();
    sending.dispose();
    notice.dispose();
    stopping.dispose();
    text.dispose();
    attachments.dispose();
    skill.dispose();
    template.dispose();
    templateHint.dispose();
  }
}

/// The message box under Home, Inbox and Chat: text (system dictation included), an
/// **Attach** menu (the photo picker or the document picker), a removable chip per staged
/// file, and a `/` button, **Prompts and skills** (or `/` typed first in an empty field), that
/// opens one sheet: the commands extensions registered (spec
/// docs/superpowers/specs/2026-12-17-pidroid-v2-phase8-extension-surfaces-design.md §5.6), the
/// prompt templates in `/files/prompts`, then the skills that are on (v1's `/skill:<name>`). A
/// chosen command runs at once with the field's text as its args, and the field is cleared (the text returns if the
/// command is refused). A chosen prompt shows as a removable
/// `Prompt: <name>` chip and its argument hint becomes the field's hint; a chosen skill as a
/// `Skill: <name>` chip; both may be set, and both are sent with the text.
///
/// Upstream pi-coding-agent's interactive mode offers templates and skills in one `/`
/// autocomplete, templates (name, description, argument hint) before skills (`/skill:<name>`)
/// (`dist/modes/interactive/interactive-mode.js` L384-413, `createBaseAutocompleteProvider`);
/// PiDroid keeps that single entry point and order as a bottom sheet with two sections.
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
    required this.templates,
    this.commands,
    this.onCommand,
    this.onStop,
    this.busy = false,
    this.enabled = true,
    this.modelTakesImages = true,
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
    String? template,
  )
  onSend;

  /// **Stop**, beside Send while a turn runs ([ComposerState.sending] or [busy]): asks for the
  /// running turn to end (its `onSend` future then completes). Null: no Stop (the button
  /// shows disabled).
  final Future<void> Function()? onStop;

  /// The conversation shown is busy or has a live extension run: **Stop** shows beside Send
  /// even with no send of this draft running, since Stop cancels the conversation's work (spec
  /// docs/superpowers/specs/2026-12-17-pidroid-v2-phase8-extension-surfaces-design.md §5.6).
  /// Send stays, because a busy conversation takes a follow-up, shown as waiting.
  final bool busy;

  /// Off while a conversation switch is in flight: neither Send nor Stop can be tapped, since
  /// the conversation they would act on is changing.
  final bool enabled;

  /// False when the conversation's model is known to take no images: a staged image then
  /// shows a notice, since the model gets a note in its place.
  final bool modelTakesImages;

  /// The skills as Settings lists them; the picker offers those whose state is `on`.
  final Future<List<UiSkill>> Function() skills;

  /// The prompt templates the sheet's Prompts section lists; throws [UiError] `not_running`
  /// while PiDroid starts (the section then reads `Starting…`).
  final Future<List<UiTemplate>> Function() templates;

  /// The commands the sheet's Commands section lists, first; null or empty: no section.
  final Future<List<UiCommand>> Function()? commands;

  /// Runs a command chosen in the sheet ([UiCommand.id]) with the field's text as its args; it
  /// throws when the command was refused, and then the text is put back.
  final Future<void> Function(String id, String args)? onCommand;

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
    if (before.isEmpty && now == '/' && !_picking) _pick(slash: true);
  }

  /// Shows the `/` sheet (the prompt templates, then the skills that are on) and chooses the
  /// row tapped. Opened by `/` ([slash]), the `/` goes when a row is chosen and stays when the
  /// sheet is dismissed.
  Future<void> _pick({bool slash = false}) async {
    _picking = true;
    final state = _state;
    try {
      final (commands, templates, on) = await (
        _loadCommands(),
        _loadTemplates(),
        _loadSkills(),
      ).wait;
      if (!mounted || !identical(state, _state)) return;
      final chosen = await showModalBottomSheet<_Pick>(
        context: context,
        showDragHandle: true,
        isScrollControlled: true,
        useSafeArea: true,
        builder: (context) =>
            _SlashSheet(commands: commands, templates: templates, skills: on),
      );
      // Another conversation was shown while the sheet was open: its draft is left alone.
      if (chosen == null || !mounted || !identical(state, _state)) return;
      switch (chosen) {
        case (_PickKind.command, final id, _):
          final text = _state.text.text;
          final args = slash && text.startsWith('/') ? text.substring(1) : text;
          _state.text.clear();
          try {
            await widget.onCommand?.call(id, args.trim());
          } catch (_) {
            // Refused (the caller shows why): the text goes back to the draft it was typed in,
            // unless something new is there.
            if (state.text.text.isEmpty) state.text.text = text;
          }
          return;
        case (_PickKind.prompt, final name, final hint):
          _state.template.value = name;
          _state.templateHint.value = hint == null || hint.isEmpty
              ? null
              : hint;
        case (_PickKind.skill, final name, _):
          _state.skill.value = name;
      }
      if (slash && _state.text.text == '/') _state.text.clear();
    } finally {
      _picking = false;
    }
  }

  /// The commands; empty when there are none or they cannot be read.
  Future<List<UiCommand>> _loadCommands() async {
    try {
      return await widget.commands?.call() ?? const [];
    } catch (_) {
      return const [];
    }
  }

  /// The templates, or null while PiDroid starts (`not_running`); empty on another error.
  Future<List<UiTemplate>?> _loadTemplates() async {
    try {
      return await widget.templates();
    } on UiError catch (e) {
      return e.code == 'not_running' ? null : const [];
    } catch (_) {
      return const [];
    }
  }

  Future<List<UiSkill>> _loadSkills() async {
    try {
      return [
        for (final s in await widget.skills())
          if (s.state == 'on') s,
      ];
    } catch (_) {
      return const [];
    }
  }

  void _clearTemplate() {
    _state.template.value = null;
    _state.templateHint.value = null;
  }

  Future<void> _send() async {
    // The draft tapped in: a refused send restores into it, whatever is shown by then.
    final state = _state;
    final text = state.text.text.trim();
    final files = state.attachments.value;
    final skill = state.skill.value;
    final template = state.template.value;
    final hint = state.templateHint.value;
    if (text.isEmpty && files.isEmpty && skill == null && template == null) {
      return;
    }
    if (state.adding.value > 0) return;
    state.text.clear();
    state.attachments.value = const [];
    state.skill.value = null;
    state.template.value = null;
    state.templateHint.value = null;
    state.notice.value = null;
    state.sending.value++;
    try {
      await widget.onSend(text, files, skill, template);
    } catch (_) {
      // Nothing was admitted: put it back for another try, before anything typed since.
      state.putBack([
        (
          text: text,
          attachments: files,
          skill: skill,
          template: template,
          templateHint: hint,
        ),
      ]);
    } finally {
      state.sending.value--;
    }
  }

  Future<void> _stop() async {
    final state = _state;
    final onStop = widget.onStop;
    if (onStop == null || state.stopping.value) return;
    state.stopping.value = true;
    try {
      await onStop();
    } finally {
      state.stopping.value = false;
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
          ListenableBuilder(
            listenable: Listenable.merge([_state.template, _state.skill]),
            builder: (context, _) {
              final template = _state.template.value;
              final skill = _state.skill.value;
              if (template == null && skill == null) {
                return const SizedBox.shrink();
              }
              return Padding(
                padding: const EdgeInsets.fromLTRB(8, 0, 8, 4),
                child: Wrap(
                  spacing: 8,
                  runSpacing: 4,
                  children: [
                    if (template != null)
                      InputChip(
                        avatar: const Icon(Icons.short_text),
                        label: Text(
                          'Prompt: $template',
                          overflow: TextOverflow.ellipsis,
                        ),
                        deleteButtonTooltipMessage: 'Remove prompt',
                        onDeleted: _clearTemplate,
                      ),
                    if (skill != null)
                      InputChip(
                        avatar: const Icon(Icons.auto_awesome_outlined),
                        label: Text(
                          'Skill: $skill',
                          overflow: TextOverflow.ellipsis,
                        ),
                        deleteButtonTooltipMessage: 'Remove skill',
                        onDeleted: () => _state.skill.value = null,
                      ),
                  ],
                ),
              );
            },
          ),
          ValueListenableBuilder(
            valueListenable: _state.notice,
            builder: (context, notice, _) => notice == null
                ? const SizedBox.shrink()
                : Padding(
                    padding: const EdgeInsets.fromLTRB(12, 0, 4, 4),
                    child: Row(
                      children: [
                        Expanded(
                          child: Text(
                            notice,
                            style: Theme.of(context).textTheme.bodySmall,
                          ),
                        ),
                        IconButton(
                          tooltip: 'Dismiss',
                          icon: const Icon(Icons.close),
                          onPressed: () => _state.notice.value = null,
                        ),
                      ],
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
                        // However many there are, the field and Send stay on screen.
                        ConstrainedBox(
                          constraints: BoxConstraints(
                            maxHeight: MediaQuery.sizeOf(context).height / 4,
                          ),
                          child: SingleChildScrollView(
                            child: Wrap(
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
                          ),
                        ),
                        if (!widget.modelTakesImages && files.any(_sentAsImage))
                          Padding(
                            padding: const EdgeInsets.only(top: 4),
                            child: Text(
                              "This model can't see images. It will get a note "
                              'in place of the picture. Pick another model to '
                              'send the picture itself.',
                              style: Theme.of(context).textTheme.bodySmall,
                            ),
                          ),
                      ],
                    ),
                  ),
          ),
          ValueListenableBuilder(
            valueListenable: _state.adding,
            builder: (context, adding, _) => adding == 0
                ? const SizedBox.shrink()
                : Padding(
                    padding: const EdgeInsets.fromLTRB(12, 0, 12, 4),
                    child: Text(
                      'Adding files…',
                      style: Theme.of(context).textTheme.bodySmall,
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
                tooltip: 'Prompts and skills',
                icon: const Text(
                  '/',
                  style: TextStyle(fontSize: 20, fontWeight: FontWeight.w600),
                ),
                onPressed: _pick,
              ),
              Expanded(
                child: ValueListenableBuilder(
                  valueListenable: _state.templateHint,
                  builder: (context, hint, _) => TextField(
                    controller: _state.text,
                    minLines: 1,
                    maxLines: 5,
                    textCapitalization: TextCapitalization.sentences,
                    decoration: InputDecoration(
                      // The chosen template's argument hint (untrusted, capped at 200
                      // characters and cleaned by Rust): placeholder text in the field only.
                      hintText: hint ?? 'Message PiDroid',
                      hintMaxLines: 1,
                      border: const OutlineInputBorder(),
                      isDense: true,
                    ),
                  ),
                ),
              ),
              // While a send of this draft runs, or the conversation is busy otherwise, Stop shows
              // beside Send: what is sent then waits for the reply.
              ListenableBuilder(
                listenable: Listenable.merge([
                  _state.sending,
                  _state.stopping,
                  _state.adding,
                ]),
                builder: (context, _) {
                  final running = _state.sending.value > 0;
                  final stop = IconButton(
                    tooltip: 'Stop',
                    icon: const Icon(Icons.stop),
                    onPressed:
                        widget.onStop == null ||
                            !widget.enabled ||
                            _state.stopping.value
                        ? null
                        : _stop,
                  );
                  final send = IconButton(
                    tooltip: 'Send',
                    icon: const Icon(Icons.send),
                    // A Stop in flight waits for every turn of the conversation to end, a
                    // follow-up sent meanwhile included.
                    onPressed:
                        widget.enabled &&
                            !_state.stopping.value &&
                            _state.adding.value == 0
                        ? _send
                        : null,
                  );
                  if (!widget.busy && !running) return send;
                  return Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [stop, send],
                  );
                },
              ),
            ],
          ),
        ],
      ),
    );
  }
}

enum _PickKind { command, prompt, skill }

/// What the `/` sheet pops: the kind, the name (a command's id), and (for a prompt) its
/// argument hint.
typedef _Pick = (_PickKind, String, String?);

/// The `/` sheet: `Prompts and skills` (`Commands, prompts and skills` when there are
/// commands), then the `Commands` section when extensions registered any (one row per
/// command: its label, its description, its extension), the `Prompts` section (one row per
/// template: name, description, argument hint), then the `Skills` section (one row per skill
/// that is on: name, description). Every name, description and hint comes from a file or an
/// extension, so each section's rows sit inside one [AgentContentFrame]; the
/// titles and the empty texts are PiDroid's own. [templates] is null while PiDroid starts.
class _SlashSheet extends StatelessWidget {
  const _SlashSheet({
    required this.commands,
    required this.templates,
    required this.skills,
  });

  final List<UiCommand> commands;
  final List<UiTemplate>? templates;
  final List<UiSkill> skills;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    Widget header(String text) => Padding(
      padding: const EdgeInsets.fromLTRB(24, 16, 24, 8),
      child: Text(text, style: theme.textTheme.titleSmall),
    );
    Widget note(String text) => Padding(
      padding: const EdgeInsets.fromLTRB(24, 0, 24, 8),
      child: Text(text),
    );
    Widget framed(List<Widget> rows) => Padding(
      padding: const EdgeInsets.symmetric(horizontal: 16),
      child: AgentContentFrame(
        capped: false,
        child: Column(mainAxisSize: MainAxisSize.min, children: rows),
      ),
    );
    final templates = this.templates;
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: 24),
          child: Text(
            commands.isEmpty
                ? 'Prompts and skills'
                : 'Commands, prompts and skills',
            style: theme.textTheme.titleMedium,
          ),
        ),
        Flexible(
          child: ListView(
            shrinkWrap: true,
            padding: const EdgeInsets.only(bottom: 24),
            children: [
              if (commands.isNotEmpty) ...[
                header('Commands'),
                framed([
                  for (final c in commands)
                    ListTile(
                      title: Text(
                        c.label,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                      subtitle: Text(
                        c.description,
                        maxLines: 2,
                        overflow: TextOverflow.ellipsis,
                      ),
                      trailing: Text(c.ext, style: theme.textTheme.bodySmall),
                      onTap: () =>
                          Navigator.of(context)
                              .pop<_Pick>((_PickKind.command, c.id, null)),
                    ),
                ]),
              ],
              header('Prompts'),
              if (templates == null)
                note('Starting…')
              else if (templates.isEmpty)
                note(
                  'No prompts yet. Ask the agent to make one, or add a .md file to /files/prompts.',
                )
              else
                framed([
                  for (final t in templates)
                    ListTile(
                      title: Text(
                        t.name,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                      subtitle: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            t.description,
                            maxLines: 2,
                            overflow: TextOverflow.ellipsis,
                          ),
                          if (t.argumentHint case final hint?
                              when hint.isNotEmpty)
                            Text(
                              hint,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: theme.textTheme.bodySmall?.copyWith(
                                fontFamily: 'monospace',
                              ),
                            ),
                        ],
                      ),
                      onTap: () => Navigator.of(
                        context,
                      ).pop<_Pick>((_PickKind.prompt, t.name, t.argumentHint)),
                    ),
                ]),
              header('Skills'),
              if (skills.isEmpty)
                note('No skills are on. Review them in Settings → Skills.')
              else
                framed([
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
                      onTap: () =>
                          Navigator.of(context)
                              .pop<_Pick>((_PickKind.skill, s.name, null)),
                    ),
                ]),
            ],
          ),
        ),
      ],
    );
  }
}
