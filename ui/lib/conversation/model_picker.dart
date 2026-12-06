// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../agent_frame.dart';
import '../gateway/gateway.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';

/// A token count, short: under 1,000 as it is, then one decimal with `k` or `M`, a `.0`
/// dropped (`999`, `1k`, `12.3k`, `1M`, `1.5M`).
String formatTokens(int n) {
  if (n < 1000) return '$n';
  String one(double v) {
    final s = v.toStringAsFixed(1);
    return s.endsWith('.0') ? s.substring(0, s.length - 2) : s;
  }

  final k = n / 1000;
  // 999,950 and up would round to `1000k`.
  return k < 999.95 ? '${one(k)}k' : '${one(n / 1000000)}M';
}

/// One line: `<model name> · thinking <level> · <used> / <window>` (`–` for a count not
/// known), ellipsized; tapping it opens [showModelPicker]. With no [agent] (none reported
/// yet), a `Choose model` chip opens the picker instead, so a model can always be picked.
///
/// Every part is runtime-reported (`UiLive.agent`), so the text sits in an
/// [AgentContentFrame], like the conversation's title (preflight Q12); the tap target around
/// it is PiDroid's.
class ChatStatsLine extends StatelessWidget {
  const ChatStatsLine({super.key, required this.agent, required this.onTap});

  final UiChatAgent? agent;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final a = agent;
    if (a == null) {
      return Padding(
        padding: const EdgeInsets.fromLTRB(12, 8, 12, 0),
        child: Align(
          alignment: AlignmentDirectional.centerStart,
          child: ActionChip(
            avatar: const Icon(Icons.tune),
            label: const Text('Choose model'),
            onPressed: onTap,
          ),
        ),
      );
    }
    String count(int? n) => n == null ? '–' : formatTokens(n);
    final text =
        '${a.modelName} · thinking ${a.thinkingLevel} · '
        '${count(a.contextTokens?.toInt())} / ${count(a.contextWindow?.toInt())}';
    return Padding(
      padding: const EdgeInsets.fromLTRB(12, 8, 12, 0),
      child: InkWell(
        onTap: onTap,
        borderRadius: const BorderRadius.all(Radius.circular(12)),
        child: _AgentLine(text, style: Theme.of(context).textTheme.bodySmall),
      ),
    );
  }
}

/// Runtime-reported text (a model name) as one plain line in an [AgentContentFrame].
class _AgentLine extends StatelessWidget {
  const _AgentLine(this.text, {this.style});

  final String text;
  final TextStyle? style;

  @override
  Widget build(BuildContext context) => AgentContentFrame(
    capped: false,
    child: Text(
      text,
      style: style,
      maxLines: 1,
      softWrap: false,
      overflow: TextOverflow.ellipsis,
    ),
  );
}

/// The chat's picker for conversation [conversationId], whose agent is [current] (null: not
/// reported yet): the models (a radio list, the current one checked), then `Thinking` (a
/// [ChoiceChip] per level of the selected model). Each pick is sent at once
/// ([Gateway.configureConversation]): a model with the current level, which Rust clamps to the
/// model's (preflight Q13); a level with the selected model. With no current level, a model
/// pick only selects, and the level pick sends both. A refusal shows its [UiError.message] in
/// the sheet.
Future<void> showModelPicker(
  BuildContext context,
  Gateway gateway,
  String conversationId,
  UiChatAgent? current,
) => _showSheet<void>(
  context,
  _ModelSheet(
    gateway: gateway,
    provider: current?.provider,
    modelId: current?.modelId,
    level: current?.thinkingLevel,
    apply: (provider, model, level) => gateway.configureConversation(
      conversationId,
      provider: provider,
      modelId: model,
      thinkingLevel: level,
    ),
  ),
);

/// Settings' picker for the default new conversations start from (owner answer A1): as
/// [showModelPicker], each pick sent with [Gateway.setDefaultAgent].
Future<void> showDefaultModelPicker(
  BuildContext context,
  Gateway gateway,
  UiAgentChoice current,
) => _showSheet<void>(
  context,
  _ModelSheet(
    gateway: gateway,
    provider: current.provider,
    modelId: current.modelId,
    level: current.thinkingLevel,
    apply: (provider, model, level) => gateway.setDefaultAgent(
      provider: provider,
      modelId: model,
      thinkingLevel: level,
    ),
  ),
);

/// The required picker for a `model_unavailable` refusal [e] (owner: never fall back to
/// another model silently). It shows [e]'s message (Rust's text) over the models; the user
/// picks a model and a level and taps **Continue**, which sets conversation
/// [conversationId]'s ([Gateway.configureConversation]) or, when null, the Settings default
/// ([Gateway.setDefaultAgent], which a new conversation starts from). Returns whether it was
/// set; false when the user cancelled.
Future<bool> pickUnavailableModel(
  BuildContext context,
  Gateway gateway,
  UiError e, {
  required String? conversationId,
}) async {
  final done = await _showSheet<bool>(
    context,
    _ModelSheet(
      gateway: gateway,
      message: e.message,
      apply: (provider, model, level) => conversationId == null
          ? gateway.setDefaultAgent(
              provider: provider,
              modelId: model,
              thinkingLevel: level,
            )
          : gateway.configureConversation(
              conversationId,
              provider: provider,
              modelId: model,
              thinkingLevel: level,
            ),
    ),
    required: true,
  );
  return done ?? false;
}

/// Runs [action]; while it is refused with `model_unavailable`, asks for a model
/// ([pickUnavailableModel] for [conversationId], null: the Settings default) and runs it
/// again. Rethrows any other error, and the refusal when the user cancels the picker.
Future<T> withModelPick<T>(
  BuildContext context,
  Gateway gateway,
  Future<T> Function() action, {
  required String? conversationId,
}) async {
  while (true) {
    try {
      return await action();
    } on UiError catch (e) {
      if (e.code != 'model_unavailable' || !context.mounted) rethrow;
      if (!await pickUnavailableModel(
        context,
        gateway,
        e,
        conversationId: conversationId,
      )) {
        rethrow;
      }
      if (!context.mounted) rethrow;
    }
  }
}

/// Material 3's modal bottom sheet (api.flutter.dev `showModalBottomSheet`; Flutter 3.50.1
/// `material/bottom_sheet.dart`). A [required] sheet is closed only by its buttons (or Back).
Future<T?> _showSheet<T>(
  BuildContext context,
  Widget sheet, {
  bool required = false,
}) => showModalBottomSheet<T>(
  context: context,
  isScrollControlled: true,
  useSafeArea: true,
  showDragHandle: !required,
  isDismissible: !required,
  enableDrag: !required,
  builder: (context) => ConstrainedBox(
    constraints: BoxConstraints(
      maxHeight: MediaQuery.sizeOf(context).height * 0.8,
    ),
    child: sheet,
  ),
);

/// The sheet: title `Model`, the models as a [RadioGroup] of [RadioListTile]s (Flutter 3.50.1
/// `widgets/radio_group.dart`, `material/radio_list_tile.dart`), then `Thinking` with a
/// [ChoiceChip] per level of the selected model (`material/choice_chip.dart`).
///
/// Without [message], each pick is applied at once once a model and a level are known
/// ([apply]; a refusal shows in the sheet and the selection goes back). With [message] (the
/// required picker), the picks only select; **Continue** applies them and closes the sheet
/// with true, **Cancel** with false. Errors show in the sheet itself (a snackbar would sit
/// under it). While a pick is applied, the radios and chips are disabled.
class _ModelSheet extends StatefulWidget {
  const _ModelSheet({
    required this.gateway,
    required this.apply,
    this.provider,
    this.modelId,
    this.level,
    this.message,
  });

  final Gateway gateway;
  final Future<void> Function(String provider, String model, String level)
  apply;

  /// The current provider, model and level (none for the required picker, or not known yet).
  final String? provider;
  final String? modelId;
  final String? level;

  /// Why a pick is required (Rust's `model_unavailable` text).
  final String? message;

  @override
  State<_ModelSheet> createState() => _ModelSheetState();
}

class _ModelSheetState extends State<_ModelSheet> {
  List<UiModel>? _models;
  String? _loadError;

  /// The last refusal, shown in the sheet.
  String? _error;
  late String? _model = widget.modelId;
  late String? _level = widget.level;

  /// A pick (or Continue) is being applied.
  bool _busy = false;

  bool get _required => widget.message != null;

  @override
  void initState() {
    super.initState();
    widget.gateway.models().then(
      (m) {
        if (mounted) setState(() => _models = m);
      },
      onError: (Object e) {
        if (mounted) setState(() => _loadError = _text(e));
      },
    );
  }

  static String _text(Object e) => e is UiError ? e.message : '$e';

  /// The provider of model [id]: the current one when it lists [id], else the first that does.
  String _providerOf(String id) {
    final current = widget.provider;
    final models = _models ?? const <UiModel>[];
    if (models.any((m) => m.id == id && m.provider == current)) return current!;
    return models.where((m) => m.id == id).firstOrNull?.provider ??
        current ??
        '';
  }

  /// Applies [model] and [level]; on a refusal shows why and runs [revert].
  Future<void> _apply(String model, String level, VoidCallback revert) async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await widget.apply(_providerOf(model), model, level);
      if (mounted) setState(() => _busy = false);
    } catch (e) {
      if (mounted) {
        setState(() {
          revert();
          _error = _text(e);
          _busy = false;
        });
      }
    }
  }

  void _pickModel(String id) {
    if (_busy || id == _model) return;
    final before = _model;
    final level = _level;
    setState(() {
      _model = id;
      // The required picker sends only a level of the selected model.
      if (_required && !_levels(id).contains(_level)) _level = null;
    });
    if (!_required && level != null) _apply(id, level, () => _model = before);
  }

  void _pickLevel(String level) {
    final model = _model;
    if (_busy || model == null) return;
    final before = _level;
    setState(() => _level = level);
    if (!_required) _apply(model, level, () => _level = before);
  }

  List<String> _levels(String id) =>
      _models?.where((m) => m.id == id).firstOrNull?.thinkingLevels ?? const [];

  Future<void> _continue() async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await widget.apply(_providerOf(_model!), _model!, _level!);
      if (mounted) Navigator.pop(context, true);
    } catch (e) {
      if (mounted) {
        setState(() {
          _error = _text(e);
          _busy = false;
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final error = TextStyle(color: theme.colorScheme.error);
    final models = _models;
    final selected = models?.where((m) => m.id == _model).firstOrNull;
    return Padding(
      padding: EdgeInsets.fromLTRB(16, _required ? 24 : 0, 16, 16),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text('Model', style: theme.textTheme.titleLarge),
          if (widget.message case final message?)
            Padding(
              padding: const EdgeInsets.only(top: 8),
              child: Text(message, style: error),
            ),
          // The current model is no longer listed (models() is the source of truth). Its id
          // is runtime-reported, so the line is PiDroid's own fixed text.
          if (models != null && _model != null && selected == null)
            Padding(
              padding: const EdgeInsets.only(top: 8),
              child: Text('This model is no longer available', style: error),
            ),
          if (_error case final e?)
            Padding(
              padding: const EdgeInsets.only(top: 8),
              child: Text(e, style: error),
            ),
          const SizedBox(height: 8),
          if (_loadError case final e?)
            Text(e, style: error)
          else if (models == null)
            const Center(child: CircularProgressIndicator())
          else
            Flexible(
              child: RadioGroup<String>(
                groupValue: selected?.id,
                onChanged: (id) {
                  if (id != null) _pickModel(id);
                },
                child: ListView(
                  shrinkWrap: true,
                  children: [
                    for (final m in models)
                      RadioListTile<String>(
                        value: m.id,
                        enabled: !_busy,
                        title: _AgentLine(m.name),
                      ),
                  ],
                ),
              ),
            ),
          if (selected != null) ...[
            const SizedBox(height: 12),
            Text('Thinking', style: theme.textTheme.titleSmall),
            const SizedBox(height: 8),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                for (final level in selected.thinkingLevels)
                  ChoiceChip(
                    label: Text(level),
                    selected: level == _level,
                    onSelected: _busy ? null : (_) => _pickLevel(level),
                  ),
              ],
            ),
          ],
          if (_required)
            Padding(
              padding: const EdgeInsets.only(top: 16),
              child: Row(
                mainAxisAlignment: MainAxisAlignment.end,
                children: [
                  TextButton(
                    onPressed: () => Navigator.pop(context, false),
                    child: const Text('Cancel'),
                  ),
                  const SizedBox(width: 8),
                  FilledButton(
                    onPressed: selected != null && _level != null && !_busy
                        ? _continue
                        : null,
                    child: const Text('Continue'),
                  ),
                ],
              ),
            ),
        ],
      ),
    );
  }
}
