import 'dart:convert';

import 'package:a2ui_core/a2ui_core.dart';
import 'package:a2ui_flutter/a2ui_flutter.dart';
import 'package:a2ui_flutter/basic_catalog.dart';
import 'package:flutter/foundation.dart';
// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../agent_frame.dart';
import '../catalog.dart';
import '../safe_markdown.dart';
import '../src/rust/ui/api/types.dart';

/// Shared by every surface: the catalog holds no per-surface state.
final CatalogImplementation _catalog = pidroidCatalog();

/// The A2UI v1.0 messages that rebuild a stored surface: `createSurface`, `updateComponents`
/// and `updateDataModel` at path `/`. Throws [FormatException] for JSON that does not parse.
List<Map<String, Object?>> surfaceMessages(UiSurface s) => [
  {
    'version': '1.0',
    'createSurface': {'surfaceId': s.id, 'catalogId': s.catalogId},
  },
  {
    'version': '1.0',
    'updateComponents': {
      'surfaceId': s.id,
      'components': jsonDecode(s.componentsJson),
    },
  },
  {
    'version': '1.0',
    'updateDataModel': {
      'surfaceId': s.id,
      'path': '/',
      'value': jsonDecode(s.dataJson),
    },
  },
];

/// One stored surface, rendered through its own [MessageProcessor] inside an
/// [AgentContentFrame]. A surface that fails to process, reports an error, or throws while it
/// builds shows only `This surface can't be shown.` with **Remove**; nothing else on the
/// page is affected (Review Focus 5). Actions are not forwarded (1d).
class SurfaceView extends StatefulWidget {
  const SurfaceView({super.key, required this.surface, this.onRemove});

  final UiSurface surface;

  /// Removes the surface (Home: `unpinSurface`).
  final VoidCallback? onRemove;

  @override
  State<SurfaceView> createState() => _SurfaceViewState();
}

class _SurfaceViewState extends State<SurfaceView> {
  late MessageProcessor<ComponentImplementation> _processor;
  final _subscriptions = <Subscription>[];
  SurfaceModel<ComponentImplementation>? _model;
  bool _broken = false;

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void didUpdateWidget(SurfaceView oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.surface != widget.surface) {
      _unload();
      _load();
    }
  }

  @override
  void dispose() {
    _unload();
    super.dispose();
  }

  void _load() {
    _broken = false;
    _model = null;
    // A stored surface is whole, so every graph check applies: a missing root, a reference
    // to no component, a cycle or an over-deep chain is an error.
    _processor = MessageProcessor<ComponentImplementation>(
      catalogs: [_catalog],
      validationConfig: ValidationConfig.strict,
    );
    _subscriptions
      ..add(_processor.model.onSurfaceCreated.subscribe((s) => _model = s))
      ..add(
        _processor.model.onError.subscribe(
          (e) => _fail('${e.code}: ${e.message}', rebuild: true),
        ),
      );
    try {
      _processor.processMessages(surfaceMessages(widget.surface));
    } on Object catch (e) {
      // A2uiError for a surface the catalog or the graph checks refuse; FormatException for
      // JSON that does not parse; anything else the processor throws on agent content.
      _fail(e);
    }
    if (_model == null) _fail('no surface');
  }

  void _unload() {
    for (final s in _subscriptions) {
      s.unsubscribe();
    }
    _subscriptions.clear();
    _processor.dispose();
  }

  /// Marks the surface broken; [rebuild] when called outside [_load] (an `onError` event,
  /// which arrives in a microtask after processing or after a build).
  void _fail(Object reason, {bool rebuild = false}) {
    if (kDebugMode) {
      debugPrint('PidroidUi surface ${widget.surface.id} broken: $reason');
    }
    if (_broken) return;
    if (rebuild) {
      if (mounted) setState(() => _broken = true);
    } else {
      _broken = true;
    }
  }

  @override
  Widget build(BuildContext context) {
    final model = _model;
    if (_broken || model == null) {
      return BrokenSurface(onRemove: widget.onRemove);
    }
    return SurfaceErrorScope(
      onRemove: widget.onRemove,
      child: AgentContentFrame(
        child: A2uiMarkdown(
          builder: _markdown,
          child: A2uiSurface(key: ObjectKey(model), surface: model),
        ),
      ),
    );
  }
}

Widget _markdown(BuildContext context, String markdown, TextStyle style) =>
    SafeMarkdown(markdown);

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
