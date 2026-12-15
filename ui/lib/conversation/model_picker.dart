// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../agent_frame.dart';
import '../gateway/gateway.dart';
import '../host.dart';
import '../settings/providers_page.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';

/// A picker row's identity: a model id is unique only within its provider.
typedef ModelKey = ({String provider, String id});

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

/// One line: the provider's name as a badge (Rust text, outside the frame), then
/// `<model name> · thinking <level> · <used> / <window>` (`–` for a count not known),
/// after `<folder> · ` (the last segment) when the conversation's folder is not `/workspace`,
/// ellipsized; tapping it opens [showModelPicker]. With no [agent] (none reported yet), a
/// `Choose model` chip opens the picker instead, so a model can always be picked.
///
/// The model text is runtime-reported (`UiLive.agent`), so it sits in an
/// [AgentContentFrame], like the conversation's title (preflight Q12); the badge and the tap
/// target around it are PiDroid's.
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
    final folder = a.folder == null ? '' : '${a.folder!.split('/').last} · ';
    final text =
        '$folder${a.modelName} · thinking ${a.thinkingLevel} · '
        '${count(a.contextTokens?.toInt())} / ${count(a.contextWindow?.toInt())}';
    return Padding(
      padding: const EdgeInsets.fromLTRB(12, 8, 12, 0),
      child: InkWell(
        onTap: onTap,
        borderRadius: const BorderRadius.all(Radius.circular(12)),
        child: Row(
          children: [
            // Empty when the conversation's provider is no longer known (removed).
            if (a.providerName.isNotEmpty) ...[
              ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 160),
                child: _Badge(a.providerName),
              ),
              const SizedBox(width: 8),
            ],
            Flexible(
              child: _AgentLine(
                text,
                style: Theme.of(context).textTheme.bodySmall,
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// A small outlined label of Rust text: a provider's name or its `Custom` or `Extension` badge.
class _Badge extends StatelessWidget {
  const _Badge(this.text);

  final String text;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return DecoratedBox(
      decoration: BoxDecoration(
        color: theme.colorScheme.secondaryContainer,
        borderRadius: const BorderRadius.all(Radius.circular(8)),
      ),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
        child: Text(
          text,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: theme.textTheme.labelSmall?.copyWith(
            color: theme.colorScheme.onSecondaryContainer,
          ),
        ),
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
/// reported yet): the models grouped by provider (a radio list, the current one checked),
/// then `Thinking` (a [ChoiceChip] per level of the selected model). Each pick is sent at
/// once ([Gateway.configureConversation]) with the row's provider: a model with the current
/// level, which Rust clamps to the model's (preflight Q13); a level with the selected model.
/// With no current level, a model pick only selects, and the level pick sends both. A refusal
/// shows its [UiError.message] in the sheet.
///
/// Above the models, a **Folder** row shows the conversation's folder (`/workspace` when
/// [current] has none) and changes it ([Gateway.setConversationFolder]) through
/// [_FolderDialog]. A new conversation starts in `/workspace`; the user picks its folder here
/// before the first send.
Future<void> showModelPicker(
  BuildContext context,
  Gateway gateway,
  Host host,
  String conversationId,
  UiChatAgent? current,
) => _showSheet<void>(
  context,
  _ModelSheet(
    gateway: gateway,
    host: host,
    provider: current?.provider,
    modelId: current?.modelId,
    level: current?.thinkingLevel,
    apply: (key, level) => gateway.configureConversation(
      conversationId,
      provider: key.provider,
      modelId: key.id,
      thinkingLevel: level,
    ),
    folder: current?.folder ?? defaultFolder,
    setFolder: (folder) =>
        gateway.setConversationFolder(conversationId, folder),
  ),
);

/// The folder a conversation runs in when none is chosen.
const defaultFolder = '/workspace';

/// Settings' picker for the default new conversations start from (owner answer A1): as
/// [showModelPicker], each pick sent with [Gateway.setDefaultAgent]. With no default stored
/// ([current] empty), nothing is selected.
Future<void> showDefaultModelPicker(
  BuildContext context,
  Gateway gateway,
  Host host,
  UiAgentChoice current,
) => _showSheet<void>(
  context,
  _ModelSheet(
    gateway: gateway,
    host: host,
    provider: current.provider,
    modelId: current.modelId,
    level: current.modelId.isEmpty ? null : current.thinkingLevel,
    apply: (key, level) => gateway.setDefaultAgent(
      provider: key.provider,
      modelId: key.id,
      thinkingLevel: level,
    ),
  ),
);

/// What the required picker answered: the [choice] (provider, model and level) and whether
/// `Also make this the default` was on ([asDefault]; then it is stored as the default too).
typedef ModelPick = ({UiAgentChoice choice, bool asDefault});

/// The required picker for a `model_unavailable` refusal [e] (owner: never fall back to
/// another model silently). It shows [e]'s message (Rust's text) over the models; the user
/// picks a model and a level and taps **Continue**. For conversation [conversationId],
/// Continue sets its provider, model and level ([Gateway.configureConversation]); for a new
/// conversation ([conversationId] null) it sets nothing itself: the caller starts the
/// conversation on the pick ([newConversationWithPick]).
///
/// The switch `Also make this the default` (on) is offered for a new conversation, and for a
/// conversation when no default is stored yet (its first send, C5); on, Continue stores the
/// pick as the Settings default as well ([Gateway.setDefaultAgent]). Returns the pick; null
/// when the user cancelled (Cancel or Back).
Future<ModelPick?> pickUnavailableModel(
  BuildContext context,
  Gateway gateway,
  UiError e, {
  required String? conversationId,
  required Host host,
}) => _showSheet<ModelPick>(
  context,
  _ModelSheet(
    gateway: gateway,
    host: host,
    message: e.message,
    offerDefault: conversationId == null
        ? _OfferDefault.always
        : _OfferDefault.whenUnset,
    onContinue: (choice, asDefault) async {
      if (conversationId != null) {
        await gateway.configureConversation(
          conversationId,
          provider: choice.provider,
          modelId: choice.modelId,
          thinkingLevel: choice.thinkingLevel,
        );
      }
      if (asDefault) {
        await gateway.setDefaultAgent(
          provider: choice.provider,
          modelId: choice.modelId,
          thinkingLevel: choice.thinkingLevel,
        );
      }
    },
  ),
  required: true,
);

/// Runs [action] for conversation [conversationId]; while it is refused with
/// `model_unavailable`, asks for a model ([pickUnavailableModel]) and runs it again. Rethrows
/// any other error, and the refusal when the user cancels the picker.
Future<T> withModelPick<T>(
  BuildContext context,
  Gateway gateway,
  Future<T> Function() action, {
  required String conversationId,
  required Host host,
}) async {
  while (true) {
    try {
      return await action();
    } on UiError catch (e) {
      if (e.code != 'model_unavailable' || !context.mounted) rethrow;
      final pick = await pickUnavailableModel(
        context,
        gateway,
        e,
        conversationId: conversationId,
        host: host,
      );
      if (pick == null || !context.mounted) rethrow;
    }
  }
}

/// Starts a new conversation ([Gateway.newConversation]) on the stored default; while it is
/// refused with `model_unavailable` (no default yet, or it cannot be used), asks for a model
/// ([pickUnavailableModel]) and starts it again: on the default just stored when
/// `Also make this the default` was on, else on the pick itself (not stored). Returns the new
/// conversation's id. Rethrows any other error, and the refusal when the user cancels.
Future<String> newConversationWithPick(
  BuildContext context,
  Gateway gateway, {
  required Host host,
}) async {
  UiAgentChoice? agent;
  while (true) {
    try {
      return await gateway.newConversation(agent: agent);
    } on UiError catch (e) {
      if (e.code != 'model_unavailable' || !context.mounted) rethrow;
      final pick = await pickUnavailableModel(
        context,
        gateway,
        e,
        conversationId: null,
        host: host,
      );
      if (pick == null || !context.mounted) rethrow;
      agent = pick.asDefault ? null : pick.choice;
    }
  }
}

/// Material 3's modal bottom sheet (api.flutter.dev `showModalBottomSheet`; Flutter 3.50.1
/// `material/bottom_sheet.dart`). A [required] sheet is closed only by its buttons (or Back).
/// The sheet rises above the keyboard (the search field).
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
  builder: (context) => Padding(
    padding: EdgeInsets.only(bottom: MediaQuery.viewInsetsOf(context).bottom),
    child: ConstrainedBox(
      constraints: BoxConstraints(
        maxHeight: MediaQuery.sizeOf(context).height * 0.8,
      ),
      child: sheet,
    ),
  ),
);

/// When the required picker offers `Also make this the default`.
enum _OfferDefault {
  /// Never (the non-required sheets).
  never,

  /// Always (a new conversation).
  always,

  /// When no default is stored ([Gateway.defaultAgent] empty): a conversation's first send.
  whenUnset,
}

/// A list entry: a provider's header (its first model names it) or a model's row.
typedef _Entry = ({UiModel model, bool header});

/// The sheet (spec 2g, Settings and picker): title `Choose model`, a search field, the models
/// grouped by provider in [Gateway.models] order, each group under its provider's name and
/// `Custom` or `Extension` badge (Rust text), each row a [RadioListTile] (Flutter 3.50.1
/// `widgets/radio_group.dart`, `material/radio_list_tile.dart`) with the model's name and
/// context window in an [AgentContentFrame]; then `Thinking` with a [ChoiceChip] per level of
/// the selected model (`material/choice_chip.dart`).
///
/// A row is a [ModelKey] (provider, model id), never the id alone. The list is lazy
/// ([ListView.builder] with fixed extents, `widgets/scroll_view.dart` `itemExtentBuilder`), so
/// it opens scrolled to the selected row without building the rows before it.
///
/// Without [message], each pick is applied at once once a model and a level are known
/// ([apply]; a refusal shows in the sheet and the selection goes back). With [message] (the
/// required picker), the picks only select; **Continue** runs [onContinue] and closes the
/// sheet with the [ModelPick], **Cancel** with null. Errors show in the sheet itself (a
/// snackbar would sit under it). While a pick is applied, the radios and chips are disabled.
class _ModelSheet extends StatefulWidget {
  const _ModelSheet({
    required this.gateway,
    required this.host,
    this.apply,
    this.onContinue,
    this.provider,
    this.modelId,
    this.level,
    this.message,
    this.offerDefault = _OfferDefault.never,
    this.folder,
    this.setFolder,
  }) : assert((apply == null) != (onContinue == null)),
       assert((message == null) == (onContinue == null)),
       assert((folder == null) == (setFolder == null));

  final Gateway gateway;

  /// Reaches Providers' sign-in from the empty list.
  final Host host;

  /// Applies a pick at once (the non-required sheets).
  final Future<void> Function(ModelKey key, String level)? apply;

  /// Applies the required picker's pick on **Continue**.
  final Future<void> Function(UiAgentChoice choice, bool asDefault)? onContinue;

  /// The current provider, model and level (none for the required picker, or not known yet;
  /// empty is none).
  final String? provider;
  final String? modelId;
  final String? level;

  /// Why a pick is required (Rust's `model_unavailable` text).
  final String? message;

  final _OfferDefault offerDefault;

  /// The conversation's folder; with [setFolder], the sheet shows the Folder row.
  final String? folder;

  /// Sets the conversation's folder and returns it normalized; throws [UiError] when Rust
  /// refuses it.
  final Future<String> Function(String folder)? setFolder;

  @override
  State<_ModelSheet> createState() => _ModelSheetState();
}

class _ModelSheetState extends State<_ModelSheet> {
  List<UiModel>? _models;
  String? _loadError;

  /// The last refusal, shown in the sheet.
  String? _error;
  late ModelKey? _key = switch ((widget.provider, widget.modelId)) {
    (final p?, final id?) when id.isNotEmpty => (provider: p, id: id),
    _ => null,
  };
  late String? _level = widget.level;
  late String? _folder = widget.folder;

  /// A pick (or Continue) is being applied.
  bool _busy = false;

  /// The search field. Its listener filters, so text set on the controller filters too.
  late final TextEditingController _search = TextEditingController()
    ..addListener(_searched);

  /// The search field's text, trimmed and lower case.
  String _query = '';

  /// Whether `Also make this the default` is shown: null while [Gateway.defaultAgent] is read.
  late bool? _offerDefault = switch (widget.offerDefault) {
    _OfferDefault.never => false,
    _OfferDefault.always => true,
    _OfferDefault.whenUnset => null,
  };

  /// `Also make this the default`.
  bool _asDefault = true;

  /// Made on the first build with the models, scrolled to the selected row.
  ScrollController? _scroll;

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
    if (_offerDefault == null) {
      widget.gateway.defaultAgent().then(
        (d) {
          if (mounted) setState(() => _offerDefault = d.modelId.isEmpty);
        },
        // Not known: the pick stays this conversation's only.
        onError: (Object _) {
          if (mounted) setState(() => _offerDefault = false);
        },
      );
    }
  }

  @override
  void dispose() {
    _search.dispose();
    _scroll?.dispose();
    super.dispose();
  }

  static String _text(Object e) => e is UiError ? e.message : '$e';

  UiModel? _find(ModelKey? key) => key == null
      ? null
      : _models
            ?.where((m) => m.provider == key.provider && m.id == key.id)
            .firstOrNull;

  /// Applies [key] and [level]; on a refusal shows why and runs [revert].
  Future<void> _apply(ModelKey key, String level, VoidCallback revert) async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await widget.apply!(key, level);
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

  Future<void> _pickFolder() async {
    final picked = await showDialog<String>(
      context: context,
      builder: (_) => _FolderDialog(
        gateway: widget.gateway,
        host: widget.host,
        current: _folder!,
        apply: widget.setFolder!,
      ),
    );
    if (picked != null && mounted) setState(() => _folder = picked);
  }

  void _pickModel(ModelKey key) {
    if (_busy || key == _key) return;
    final before = _key;
    final level = _level;
    setState(() {
      _key = key;
      // The required picker sends only a level of the selected model.
      final levels = _find(key)?.thinkingLevels ?? const <String>[];
      if (_required && !levels.contains(_level)) _level = null;
    });
    if (!_required && level != null) _apply(key, level, () => _key = before);
  }

  void _pickLevel(String level) {
    final key = _key;
    if (_busy || key == null) return;
    final before = _level;
    setState(() => _level = level);
    if (!_required) _apply(key, level, () => _level = before);
  }

  Future<void> _continue() async {
    final key = _key!;
    final asDefault = _offerDefault == true && _asDefault;
    final choice = UiAgentChoice(
      provider: key.provider,
      modelId: key.id,
      thinkingLevel: _level!,
      available: true,
    );
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await widget.onContinue!(choice, asDefault);
      if (mounted) {
        Navigator.pop<ModelPick>(context, (
          choice: choice,
          asDefault: asDefault,
        ));
      }
    } catch (e) {
      if (mounted) {
        setState(() {
          _error = _text(e);
          _busy = false;
        });
      }
    }
  }

  /// The models matching the search, each group after its header, in [Gateway.models] order
  /// (a provider's models stay together under its first header).
  List<_Entry> _entries(List<UiModel> models) {
    bool matches(UiModel m) =>
        _query.isEmpty ||
        m.name.toLowerCase().contains(_query) ||
        m.id.toLowerCase().contains(_query) ||
        m.providerName.toLowerCase().contains(_query);
    final groups = <String, List<UiModel>>{};
    for (final m in models) {
      if (matches(m)) (groups[m.provider] ??= []).add(m);
    }
    return [
      for (final group in groups.values) ...[
        (model: group.first, header: true),
        for (final m in group) (model: m, header: false),
      ],
    ];
  }

  void _searched() {
    final q = _search.text.trim().toLowerCase();
    if (q == _query) return;
    setState(() => _query = q);
    final scroll = _scroll;
    if (scroll != null && scroll.hasClients) scroll.jumpTo(0);
  }

  Widget _header(ThemeData theme, UiModel m) => Align(
    alignment: AlignmentDirectional.bottomStart,
    child: Padding(
      padding: const EdgeInsetsDirectional.fromSTEB(16, 8, 16, 4),
      child: Row(
        children: [
          Flexible(
            child: Text(
              m.providerName,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: theme.textTheme.titleSmall?.copyWith(
                color: theme.colorScheme.primary,
              ),
            ),
          ),
          if (m.providerBadge case final badge?) ...[
            const SizedBox(width: 8),
            _Badge(badge),
          ],
        ],
      ),
    ),
  );

  Widget _row(UiModel m) => RadioListTile<ModelKey>(
    value: (provider: m.provider, id: m.id),
    enabled: !_busy,
    title: AgentContentFrame(
      capped: false,
      child: Row(
        children: [
          Expanded(
            child: Text(
              m.name,
              maxLines: 1,
              softWrap: false,
              overflow: TextOverflow.ellipsis,
            ),
          ),
          const SizedBox(width: 8),
          Text(formatTokens(m.contextWindow.toInt())),
        ],
      ),
    ),
  );

  Widget _list(ThemeData theme, List<UiModel> models, UiModel? selected) {
    if (models.isEmpty) {
      return Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const Text('No models. Add a key in Settings → Providers.'),
          const SizedBox(height: 8),
          FilledButton(
            onPressed: () => Navigator.of(context).push(
              MaterialPageRoute<void>(
                builder: (_) =>
                    ProvidersPage(gateway: widget.gateway, host: widget.host),
              ),
            ),
            child: const Text('Open Providers'),
          ),
        ],
      );
    }
    final entries = _entries(models);
    // Fixed extents (grown with the text size) let the lazy list open at the selected row.
    final scale = MediaQuery.textScalerOf(context).scale(14) / 14;
    final grow = scale < 1 ? 1.0 : scale;
    final rowExtent = 64 * grow;
    final headerExtent = 40 * grow;
    double extent(int i) => entries[i].header ? headerExtent : rowExtent;
    _scroll ??= () {
      final at = selected == null
          ? -1
          : entries.indexWhere((e) => !e.header && e.model == selected);
      var offset = 0.0;
      for (var i = 0; i < at; i++) {
        offset += extent(i);
      }
      // One entry of context above the selected row (its header, or the row before).
      if (at > 0) offset -= extent(at - 1);
      return ScrollController(initialScrollOffset: offset);
    }();
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        TextField(
          controller: _search,
          decoration: const InputDecoration(
            hintText: 'Search models',
            prefixIcon: Icon(Icons.search),
          ),
        ),
        const SizedBox(height: 8),
        if (entries.isEmpty)
          const Padding(
            padding: EdgeInsets.symmetric(vertical: 16),
            child: Text('No models match'),
          )
        else
          Flexible(
            child: RadioGroup<ModelKey>(
              groupValue: selected == null
                  ? null
                  : (provider: selected.provider, id: selected.id),
              onChanged: (key) {
                if (key != null) _pickModel(key);
              },
              child: ListView.builder(
                controller: _scroll,
                shrinkWrap: true,
                itemCount: entries.length,
                itemExtentBuilder: (i, _) =>
                    i < entries.length ? extent(i) : null,
                itemBuilder: (context, i) => entries[i].header
                    ? _header(theme, entries[i].model)
                    : _row(entries[i].model),
              ),
            ),
          ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final error = TextStyle(color: theme.colorScheme.error);
    final models = _models;
    final selected = _find(_key);
    return Padding(
      padding: EdgeInsets.fromLTRB(16, _required ? 24 : 0, 16, 16),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text('Choose model', style: theme.textTheme.titleLarge),
          if (_folder case final folder?)
            ListTile(
              contentPadding: EdgeInsets.zero,
              leading: const Icon(Icons.folder_outlined),
              title: const Text('Folder'),
              subtitle: _AgentLine(folder),
              enabled: !_busy,
              onTap: _pickFolder,
            ),
          if (widget.message case final message?)
            Padding(
              padding: const EdgeInsets.only(top: 8),
              child: Text(message, style: error),
            ),
          // The current model is no longer listed (models() is the source of truth). Its id
          // is runtime-reported, so the line is PiDroid's own fixed text.
          if (models != null && _key != null && selected == null)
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
            Flexible(child: _list(theme, models, selected)),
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
          if (_required && _offerDefault == true)
            Padding(
              padding: const EdgeInsets.only(top: 8),
              child: SwitchListTile(
                contentPadding: EdgeInsets.zero,
                title: const Text('Also make this the default'),
                value: _asDefault,
                onChanged: _busy
                    ? null
                    : (on) => setState(() => _asDefault = on),
              ),
            ),
          if (_required)
            Padding(
              padding: const EdgeInsets.only(top: 16),
              child: Row(
                mainAxisAlignment: MainAxisAlignment.end,
                children: [
                  TextButton(
                    onPressed: () => Navigator.pop<ModelPick>(context),
                    child: const Text('Cancel'),
                  ),
                  const SizedBox(width: 8),
                  FilledButton(
                    onPressed:
                        selected != null &&
                            _level != null &&
                            _offerDefault != null &&
                            !_busy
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

/// The folder picker: [current] checked among `/workspace` and the clones under
/// `/files/repos` ([Gateway.folderChoices]) and the `/shared` trees ([Host.folders]), then
/// `Other folder…`, a path typed under `/workspace`, `/files` or a `/shared` tree. A pick is
/// applied at once ([apply]); the dialog closes with the folder Rust stored, or stays open with
/// Rust's message when it is refused (a busy conversation too). While a pick is applied, the
/// dialog can't be closed. Clone names under `/files/repos` are often the agent's choice, so
/// the choices sit in an [AgentContentFrame].
class _FolderDialog extends StatefulWidget {
  const _FolderDialog({
    required this.gateway,
    required this.host,
    required this.current,
    required this.apply,
  });

  final Gateway gateway;
  final Host host;
  final String current;
  final Future<String> Function(String folder) apply;

  @override
  State<_FolderDialog> createState() => _FolderDialogState();
}

class _FolderDialogState extends State<_FolderDialog> {
  List<String>? _choices;
  String? _error;
  bool _busy = false;

  /// `Other folder…` was tapped: the path field shows.
  bool _typing = false;
  final _typed = TextEditingController();

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void dispose() {
    _typed.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    var own = const [defaultFolder];
    var shared = const <String>[];
    // Either list may fail; the other choices and `Other folder…` stay offered.
    try {
      own = await widget.gateway.folderChoices();
    } catch (e) {
      _error = e is UiError ? e.message : '$e';
    }
    try {
      shared = await widget.host.folders();
    } catch (e) {
      _error ??= e is UiError ? e.message : '$e';
    }
    if (mounted) {
      setState(
        () => _choices = [...own, for (final name in shared) '/shared/$name'],
      );
    }
  }

  Future<void> _use(String folder) async {
    if (folder == widget.current) {
      Navigator.pop<String>(context);
      return;
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final stored = await widget.apply(folder);
      if (mounted) Navigator.pop<String>(context, stored);
    } catch (e) {
      if (mounted) {
        setState(() {
          _error = e is UiError ? e.message : '$e';
          _busy = false;
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return PopScope(canPop: !_busy, child: _dialog(theme, _choices));
  }

  Widget _dialog(ThemeData theme, List<String>? choices) {
    return AlertDialog(
      title: const Text('Folder'),
      contentPadding: const EdgeInsets.fromLTRB(0, 16, 0, 0),
      content: SizedBox(
        width: double.maxFinite,
        child: ListView(
          shrinkWrap: true,
          children: [
            if (choices == null)
              const Center(child: CircularProgressIndicator()),
            for (final f in choices ?? const <String>[])
              ListTile(
                enabled: !_busy,
                title: _AgentLine(f),
                trailing: f == widget.current ? const Icon(Icons.check) : null,
                onTap: () => _use(f),
              ),
            if (choices != null)
              ListTile(
                enabled: !_busy,
                title: const Text('Other folder…'),
                onTap: () => setState(() => _typing = true),
              ),
            if (_typing)
              Padding(
                padding: const EdgeInsets.symmetric(horizontal: 24),
                child: TextField(
                  controller: _typed,
                  autofocus: true,
                  enabled: !_busy,
                  decoration: const InputDecoration(hintText: '/files/…'),
                  onSubmitted: (v) => _use(v.trim()),
                ),
              ),
            if (_error case final e?)
              Padding(
                padding: const EdgeInsets.fromLTRB(24, 8, 24, 0),
                child: Text(
                  e,
                  style: TextStyle(color: theme.colorScheme.error),
                ),
              ),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: _busy ? null : () => Navigator.pop<String>(context),
          child: const Text('Cancel'),
        ),
        if (_typing)
          FilledButton(
            onPressed: _busy ? null : () => _use(_typed.text.trim()),
            child: const Text('Use folder'),
          ),
      ],
    );
  }
}
