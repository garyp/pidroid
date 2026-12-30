import 'dart:async';
import 'dart:convert';

import 'package:a2ui_core/a2ui_core.dart';
import 'package:a2ui_flutter/a2ui_flutter.dart';
import 'package:a2ui_flutter/basic_catalog.dart';
import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../agent_frame.dart';
import '../app_catalog.dart';
import '../catalog.dart';
import '../charts/charts_catalog.dart';
import '../conversation/model_picker.dart' show withModelPick;
import '../safe_markdown.dart';
import '../src/rust/ui/api.dart' show UiError;
import '../src/rust/ui/api/types.dart';

/// The device's primary locale as a BCP 47 tag, region included. Not
/// `Localizations.localeOf`: the app supports Material's languages only, without regions, so
/// that would drop the region the number and date formats need.
String _deviceLocale() =>
    WidgetsBinding.instance.platformDispatcher.locale.toLanguageTag();

/// The A2UI v1.0 messages that rebuild a stored surface under the `surfaceId` it was pinned
/// from (so its actions name the surface the agent made): `createSurface`, `updateComponents`
/// and `updateDataModel` at path `/`. Throws [FormatException] for JSON that does not parse.
List<Map<String, Object?>> surfaceMessages(UiSurface s) => [
  {
    'version': '1.0',
    'createSurface': {'surfaceId': s.surfaceKey, 'catalogId': s.catalogId},
  },
  {
    'version': '1.0',
    'updateComponents': {
      'surfaceId': s.surfaceKey,
      'components': jsonDecode(s.componentsJson),
    },
  },
  {
    'version': '1.0',
    'updateDataModel': {
      'surfaceId': s.surfaceKey,
      'path': '/',
      'value': jsonDecode(s.dataJson),
    },
  },
];

/// One surface, rendered through its own [MessageProcessor] inside an [AgentContentFrame]:
/// a stored surface ([surface], Home) or one surface's wire messages ([messages], a
/// `render_ui` call in the chat). A surface that fails to process, reports an error while
/// it is processed, or throws while it builds shows only `This surface can't be shown.`
/// (with **Remove** when [onRemove] is set); nothing else on the page is affected (Review
/// Focus 5). A surface its messages delete (`deleteSurface`, upstream's
/// `SurfaceGroupModel.onSurfaceDeleted`, a2ui_core 0.12.0 `surface_group_model.dart` L36) shows
/// a short `Removed` line instead of its frame, without [footer].
///
/// What the surface sends the agent takes upstream's renderer→agent path (plan 1d Task 16):
/// the processor's `outboundListener` with `unifiedOutbound: true` (a2ui_core 0.12.0
/// `processor.dart`) gets each `ActionMessage` and each `ErrorMessage`, and this view sends
/// its `toJson()` with the host context ([surfaceKey], [conversationId]) through
/// [Gateway.sendUiMessage]. Actions always go (a refusal shows in a snackbar); renderer
/// errors only with [forwardErrors] (the chat's inline surfaces, so the model can fix the UI),
/// else they are logged in debug builds. Function calls stay in the renderer; nothing else
/// is sent. Functions format for the device locale; a
/// locale change rebuilds the surface. Its catalog is built for this view from the
/// [SurfaceServices] above it (media through the gateway, `openUrl` to the shell).
class SurfaceView extends StatefulWidget {
  const SurfaceView({
    super.key,
    this.surface,
    this.messages,
    this.footer,
    this.onRemove,
    this.framed = true,
    this.framePadding = AgentContentFrame.defaultPadding,
    this.surfaceKey,
    this.conversationId,
    this.forwardErrors = false,
    this.renderId,
    this.openModelPicker,
    this.appData,
  }) : assert((surface == null) != (messages == null));

  /// Set for a slot surface: it gets [pidroidAppCatalog] (its `openModelPicker` calls this)
  /// besides the chat's catalogs. Chat surfaces leave it null and have no app functions.
  final VoidCallback? openModelPicker;

  /// The app's data for the surface, written at `/app` of its data model on load and each
  /// time it changes ([appData]); null for a surface that has none.
  final Map<String, Object?>? appData;

  /// The render that drew the surface (its `render_ui` result's entry id), sent with each
  /// renderer error: the runtime reports each render once, and only the newest render of the
  /// surface.
  final String? renderId;

  /// The surface key its messages carry: the A2UI `surfaceId`, or `tool:<callId>` for a tool
  /// view. Default: a stored surface's `surfaceKey`; null for wire messages sends nothing.
  final String? surfaceKey;

  /// The conversation its messages go to. Default: a stored surface's `conversationId`.
  final String? conversationId;

  /// Renderer errors are sent too (the chat's inline surfaces).
  final bool forwardErrors;

  final UiSurface? surface;

  /// A2UI v1.0 messages that create one surface (the first `createSurface` among them is
  /// the one shown), then update it. Messages appended later apply to the live surface.
  final List<Map<String, Object?>>? messages;

  /// PiDroid chrome shown under the frame, outside it, once the surface renders (the chat's
  /// **Pin to Home**). It gets the live surface, edits included.
  final Widget Function(SurfaceModel<ComponentImplementation> model)? footer;

  /// Removes the surface (Home: `unpinSurface`).
  final VoidCallback? onRemove;

  /// Draws the surface in its own [AgentContentFrame]. False only where the caller's frame
  /// already holds it (a tool view inside its row's frame), so there is one frame and one
  /// height cap.
  final bool framed;

  /// The space between that frame and the surface.
  final EdgeInsets framePadding;

  @override
  State<SurfaceView> createState() => _SurfaceViewState();
}

class _SurfaceViewState extends State<SurfaceView> with WidgetsBindingObserver {
  late MessageProcessor<ComponentImplementation> _processor;
  final _subscriptions = <Subscription>[];
  SurfaceModel<ComponentImplementation>? _model;
  bool _broken = false;

  /// The messages deleted the surface shown ([SurfaceView] doc).
  bool _deleted = false;
  String _locale = _deviceLocale();
  SurfaceServices? _services;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final services = SurfaceServices.of(context);
    final old = _services;
    if (old != null &&
        old.gateway == services.gateway &&
        old.openUrl == services.openUrl) {
      return;
    }
    if (_services != null) _unload();
    _services = services;
    _load();
  }

  @override
  void didChangeLocales(List<Locale>? locales) {
    final locale = _deviceLocale();
    if (locale == _locale) return;
    setState(() {
      _locale = locale;
      _unload();
      _load();
    });
  }

  /// For logs: the stored surface's id, or the wire surface's.
  String get _name => widget.surface?.id ?? 'inline';

  @override
  void didUpdateWidget(SurfaceView oldWidget) {
    super.didUpdateWidget(oldWidget);
    // Each feed push decodes the call's messages again: only a real change reloads (and so
    // drops what the user typed). Messages appended to the old ones (a later `render_ui`
    // call's update, Task 4) are applied to the live surface, as a renderer applies an
    // agent's stream, so what the user typed stays unless the update writes that path.
    if (oldWidget.surface != widget.surface) {
      _unload();
      _load();
      return;
    }
    if (!_sameData(oldWidget.appData, widget.appData)) _writeAppData();
    final before = oldWidget.messages;
    final after = widget.messages;
    if (before == null || after == null) return;
    final tail = _appended(before, after);
    if (tail == null) {
      _unload();
      _load();
    } else if (tail.isNotEmpty && !_broken) {
      _process(tail);
    }
  }

  static bool _sameData(Map<String, Object?>? a, Map<String, Object?>? b) =>
      jsonEncode(a) == jsonEncode(b);

  /// Writes [SurfaceView.appData] at `/app` of the surface's data model.
  void _writeAppData() {
    final data = widget.appData;
    final model = _model;
    if (data == null || model == null || _broken) return;
    _process([
      {
        'version': '1.0',
        'updateDataModel': {
          'surfaceId': model.id,
          'path': '/app',
          'value': data,
        },
      },
    ]);
  }

  /// The messages [after] adds to [before] when [before] is a prefix of it (compared by
  /// `jsonEncode` of each); null when it is not.
  static List<Map<String, Object?>>? _appended(
    List<Map<String, Object?>> before,
    List<Map<String, Object?>> after,
  ) {
    if (after.length < before.length) return null;
    for (var i = 0; i < before.length; i++) {
      if (jsonEncode(before[i]) != jsonEncode(after[i])) return null;
    }
    return after.sublist(before.length);
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _unload();
    super.dispose();
  }

  void _load() {
    _broken = false;
    _deleted = false;
    _model = null;
    _sentExpressionErrors.clear();
    final stored = widget.surface;
    final services = _services!;
    _processor = MessageProcessor<ComponentImplementation>(
      catalogs: [
        if (widget.openModelPicker case final open?)
          pidroidAppCatalog(
            openUrl: services.openUrl,
            gateway: services.gateway,
            locale: _locale,
            openModelPicker: open,
          ),
        pidroidCatalog(
          openUrl: services.openUrl,
          gateway: services.gateway,
          locale: _locale,
        ),
        chartsCatalog(),
      ],
      // A stored surface is whole, so a missing root or a reference to no component is an
      // error. Wire messages are checked one by one, so the graph checks a surface built
      // across several messages cannot pass yet are relaxed, as upstream does for an agent's
      // payload (a2ui_flutter-0.5.0 `test/catalog/basic/examples_test.dart` `_render`).
      validationConfig: stored != null ? _storedConfig : _wireConfig,
      outboundListener: _outbound,
      unifiedOutbound: true,
    );
    _subscriptions
      ..add(_processor.model.onSurfaceCreated.subscribe((s) => _model ??= s))
      ..add(_processor.model.onSurfaceDeleted.subscribe(_onDeleted))
      ..add(_processor.model.onError.subscribe(_onError));
    try {
      _process(stored != null ? surfaceMessages(stored) : widget.messages!);
    } on FormatException catch (e) {
      // A stored surface's JSON that does not parse.
      _fail(e);
    }
    if (_model == null && !_deleted) _fail('no surface');
    _writeAppData();
  }

  /// Upstream disposed the surface shown: from now on the view shows `Removed`. Called while
  /// messages are processed ([_load], or [didUpdateWidget] for appended ones), before the
  /// next build.
  void _onDeleted(String id) {
    if (id != _model?.id) return;
    _model = null;
    _deleted = true;
  }

  /// Runs [messages] through the processor; a message it refuses marks the surface broken.
  void _process(List<Map<String, Object?>> messages) {
    try {
      // Upstream's synchronous error report: the errors of the messages that failed
      // (a surface the catalog or the graph checks refuse), without rethrowing.
      final errors = _processor.processMessagesWithErrors(messages);
      if (errors.isNotEmpty) {
        _fail(
          errors.map((m) => '${m.error.code}: ${m.error.message}').join('; '),
        );
      }
    } on Object catch (e) {
      // Anything else the processor throws on agent content.
      _fail(e);
    }
  }

  /// An error after processing comes from an interaction (an `openUrl` that fails, an
  /// action with no event name) or a data change: it is logged in debug builds and the
  /// surface stays. (Processing errors also arrive here; [_load] has handled them.)
  void _onError(A2uiRendererError e) {
    if (kDebugMode) {
      debugPrint('PidroidUi surface $_name error: ${e.code}: ${e.message}');
    }
    // A formula or function call the agent wrote that cannot run (a chart's `sample`) is the
    // agent's to fix: send each distinct message once, so a slider drag does not repeat it, and
    // at most [_maxExpressionErrors] per load, so an edited formula does not send one per change.
    if (widget.forwardErrors &&
        e.code == 'EXPRESSION_ERROR' &&
        _sentExpressionErrors.length < _maxExpressionErrors &&
        _sentExpressionErrors.add(e.message)) {
      _outbound(ErrorMessage(version: '1.0', error: e));
    }
  }

  static const _maxExpressionErrors = 3;

  /// The expression errors already sent to the agent for this load.
  final _sentExpressionErrors = <String>{};

  /// Sends [message] to the agent when it is an action, or a renderer error with
  /// [SurfaceView.forwardErrors]; logs anything else in debug builds.
  void _outbound(RendererToAgentMessage message) {
    final key = widget.surfaceKey ?? widget.surface?.surfaceKey;
    final send = switch (message) {
      ActionMessage() => true,
      ErrorMessage() => widget.forwardErrors,
      _ => false,
    };
    final conversationId =
        widget.conversationId ?? widget.surface?.conversationId;
    // A pin with no conversation sends nothing: its actions never fall back to the
    // conversation shown.
    final orphan = widget.surface != null && conversationId == null;
    if (key == null || !send || orphan) {
      if (kDebugMode) {
        debugPrint(
          'PidroidUi surface $_name not sent: ${jsonEncode(message.toJson())}',
        );
      }
      return;
    }
    final m = UiRendererMessage(
      surfaceKey: key,
      conversationId: conversationId,
      messageJson: jsonEncode(message.toJson()),
      renderId: message is ErrorMessage ? widget.renderId : null,
    );
    unawaited(_send(m, action: message is ActionMessage));
  }

  /// Sends [m]; a refused action shows Rust's message (or a fixed one) in a snackbar. An
  /// action to a conversation whose model pi-ai no longer lists asks for another first, then
  /// goes again ([withModelPick]); a renderer error does not ask.
  Future<void> _send(UiRendererMessage m, {required bool action}) async {
    final messenger = action ? ScaffoldMessenger.maybeOf(context) : null;
    final gateway = _services!.gateway;
    final conversation = m.conversationId;
    String text;
    try {
      if (action && conversation != null && conversation.isNotEmpty) {
        await withModelPick(
          context,
          gateway,
          () => gateway.sendUiMessage(m),
          conversationId: conversation,
          host: _services!.host,
        );
      } else {
        await gateway.sendUiMessage(m);
      }
      return;
    } on UiError catch (e) {
      text = e.message;
    } on Object {
      text = "Couldn't send that to the agent.";
    }
    if (kDebugMode) debugPrint('PidroidUi surface $_name send failed: $text');
    // Said even if the surface is gone by now: the messenger outlives it.
    if (messenger != null && messenger.mounted) {
      messenger.showSnackBar(SnackBar(content: Text(text)));
    }
  }

  void _unload() {
    for (final s in _subscriptions) {
      s.unsubscribe();
    }
    _subscriptions.clear();
    _processor.dispose();
  }

  /// Marks the surface broken (called from [_load], before the next build).
  void _fail(Object reason) {
    if (kDebugMode) {
      debugPrint('PidroidUi surface $_name broken: $reason');
    }
    _broken = true;
  }

  @override
  Widget build(BuildContext context) {
    if (_deleted && !_broken) {
      final theme = Theme.of(context);
      // PiDroid's own words, as the chat's `Replaced below`: outside the agent's frame.
      return Text(
        'Removed',
        style: theme.textTheme.bodySmall?.copyWith(
          color: theme.colorScheme.onSurfaceVariant,
        ),
      );
    }
    final model = _model;
    if (_broken || model == null) {
      return BrokenSurface(onRemove: widget.onRemove);
    }
    final footer = widget.footer;
    final Widget content = A2uiMarkdown(
      builder: _markdown,
      child: A2uiSurface(key: ObjectKey(model), surface: model),
    );
    final frame = widget.framed
        ? AgentContentFrame(padding: widget.framePadding, child: content)
        : content;
    return SurfaceErrorScope(
      // A new surface starts unbroken.
      key: ObjectKey(model),
      onRemove: widget.onRemove,
      child: footer == null
          ? frame
          : Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [frame, footer(model)],
            ),
    );
  }
}

/// How a stored surface is checked. A2UI has no message that removes a component, so an
/// update that rewrites a parent's children leaves the old child stored, unreachable from the
/// root; upstream accepts it (a2ui_core 0.12.0 `ValidationConfig.allowOrphanComponents`,
/// `@a2ui/agent` `RendererState.checkTopology`). It is not drawn.
const _storedConfig = ValidationConfig(allowOrphanComponents: true);

/// How wire messages are checked (see [_SurfaceViewState._load]).
const _wireConfig = ValidationConfig(
  allowOrphanComponents: true,
  allowDanglingReferences: true,
  allowMissingRoot: true,
);

/// Not selectable: a selectable text's gestures win over the Button around it, so a
/// surface's buttons would never press. Links are plain text (upstream
/// `markdown_subset.yaml`).
Widget _markdown(BuildContext context, String markdown, TextStyle style) =>
    SafeMarkdown(markdown, selectable: false, plainLinks: true);

/// The tile of a surface that cannot render.
class BrokenSurface extends StatelessWidget {
  const BrokenSurface({super.key, this.onRemove});

  final VoidCallback? onRemove;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Container(
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        border: Border.all(color: scheme.outlineVariant),
        borderRadius: BorderRadius.circular(12),
      ),
      child: Row(
        children: [
          Icon(Icons.error_outline, color: scheme.error),
          const SizedBox(width: 12),
          const Expanded(child: Text("This surface can't be shown.")),
          if (onRemove != null)
            TextButton(onPressed: onRemove, child: const Text('Remove')),
        ],
      ),
    );
  }
}

/// Shows [BrokenSurface] in place of [child] once anything below it throws while it builds.
///
/// Flutter has one global [ErrorWidget.builder]; [surfaceErrorWidgetBuilder] (installed by
/// `main`) reports each build error to the nearest scope, and leaves errors outside every
/// scope to the builder it wraps.
class SurfaceErrorScope extends StatefulWidget {
  const SurfaceErrorScope({super.key, required this.child, this.onRemove});

  final Widget child;
  final VoidCallback? onRemove;

  @override
  State<SurfaceErrorScope> createState() => _SurfaceErrorScopeState();
}

class _SurfaceErrorScopeState extends State<SurfaceErrorScope> {
  bool _failed = false;

  void _report(FlutterErrorDetails details) {
    if (_failed || !mounted) return;
    if (kDebugMode) {
      debugPrint('PidroidUi surface build error: ${details.exception}');
    }
    setState(() => _failed = true);
  }

  @override
  Widget build(BuildContext context) => _failed
      ? BrokenSurface(onRemove: widget.onRemove)
      : _ScopeMarker(state: this, child: widget.child);
}

class _ScopeMarker extends InheritedWidget {
  const _ScopeMarker({required this.state, required super.child});

  final _SurfaceErrorScopeState state;

  @override
  bool updateShouldNotify(_ScopeMarker oldWidget) => state != oldWidget.state;
}

/// An [ErrorWidget.builder] that reports a build error under a [SurfaceErrorScope] to that
/// scope (which then replaces its subtree), and builds every other error with [fallback].
ErrorWidgetBuilder surfaceErrorWidgetBuilder(ErrorWidgetBuilder fallback) =>
    (details) => _ScopedError(details: details, fallback: fallback);

class _ScopedError extends StatelessWidget {
  const _ScopedError({required this.details, required this.fallback});

  final FlutterErrorDetails details;
  final ErrorWidgetBuilder fallback;

  @override
  Widget build(BuildContext context) {
    final scope = context.getInheritedWidgetOfExactType<_ScopeMarker>();
    if (scope == null) return fallback(details);
    // Not during this build: the scope rebuilds in the next frame.
    WidgetsBinding.instance.addPostFrameCallback(
      (_) => scope.state._report(details),
    );
    return const SizedBox.shrink();
  }
}
