import 'dart:async';
import 'dart:convert';

import 'package:a2ui_core/a2ui_core.dart';
import 'package:a2ui_flutter/a2ui_flutter.dart';
import 'package:material_ui/material_ui.dart';

import '../gateway/gateway.dart';
import '../home/surface_view.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';

/// What one `render_ui` drew: its details' `messages`, the `surfaceIds` it created and the
/// `updatedIds` it updated in place.
typedef RenderCall = ({
  List<Map<String, Object?>> messages,
  List<String> surfaceIds,
  List<String> updatedIds,
});

/// A done, successful `render_ui` call: its details' `messages`, the `surfaceIds` it created
/// and the `updatedIds` it updated in place (Task 4). Null for any other item, or details that
/// do not hold all three.
RenderCall? renderUiCall(UiItem item) {
  final tool = item.tool;
  if (tool == null ||
      tool.name != 'render_ui' ||
      !tool.done ||
      tool.isError ||
      tool.detailsJson == null) {
    return null;
  }
  try {
    return _renderOf(jsonDecode(tool.detailsJson!));
  } on FormatException {
    // Not JSON: not a render_ui result the UI can show.
    return null;
  }
}

/// Everything a done `codemode` item's script drew with `tools.render_ui`, as one call: the
/// `renders` its details carry (a nested call's result goes back to the script and never enters
/// the transcript, so the runtime lists each successful one here), oldest first. The script may
/// have failed after drawing: what it drew is on screen either way. Null for any other item, or
/// a script that drew nothing.
RenderCall? codemodeRenders(UiItem item) {
  final tool = item.tool;
  if (tool == null ||
      tool.name != 'codemode' ||
      !tool.done ||
      tool.detailsJson == null) {
    return null;
  }
  try {
    final details = jsonDecode(tool.detailsJson!);
    if (details is! Map<String, Object?> ||
        details['renders'] is! List<Object?>) {
      return null;
    }
    final messages = <Map<String, Object?>>[];
    final surfaceIds = <String>{};
    final updatedIds = <String>{};
    for (final r in details['renders'] as List<Object?>) {
      final call = _renderOf(r);
      if (call == null) continue;
      messages.addAll(call.messages);
      surfaceIds.addAll(call.surfaceIds);
      updatedIds.addAll(call.updatedIds);
    }
    if (messages.isEmpty) return null;
    return (
      messages: messages,
      surfaceIds: surfaceIds.toList(),
      updatedIds: updatedIds.toList(),
    );
  } on FormatException {
    return null;
  }
}

RenderCall? _renderOf(Object? details) {
  if (details
      case {
        'messages': final List<Object?> messages,
        'surfaceIds': final List<Object?> ids,
        'updatedIds': final List<Object?> updated,
      }
      when messages.every((m) => m is Map<String, Object?>) &&
          ids.every((i) => i is String) &&
          updated.every((i) => i is String)) {
    return (
      messages: messages.cast<Map<String, Object?>>(),
      surfaceIds: ids.cast<String>(),
      updatedIds: updated.cast<String>(),
    );
  }
  return null;
}

/// The surface an A2UI v1.0 message is about (each names it in its one payload object).
String? surfaceIdOf(Map<String, Object?> message) {
  for (final v in message.values) {
    if (v case {'surfaceId': final String id}) return id;
  }
  return null;
}

/// One surface of a conversation as the chat shows it: where it shows, which render its
/// errors name, and what it is made of.
typedef SurfaceTrack = ({
  String homeKey,
  String? renderId,
  List<Map<String, Object?>> messages,
});

/// For each surfaceId: the item key of the call whose createSurface made the live surface, the
/// result id of the newest call that touched it (its renderer errors name it), and every message
/// about it from that call on, in order. A later createSurface starts a new track.
///
/// A conversation is a canvas (`@a2ui/agent` README "Chat and canvas"): a later `render_ui`
/// call updates a surface where it was created, so the surface shows once, at its creating
/// row, with every update folded in. An update whose creating call is not loaded (older than
/// "Show older messages") has no track. A `deleteSurface` folds in too: the row then shows `Removed`
/// ([SurfaceView]), until a create starts a new track. A delete never touches a pin on Home.
Map<String, SurfaceTrack> surfaceTracks(UiConversation conv) {
  final tracks = <String, SurfaceTrack>{};
  for (final item in conv.items) {
    final call = renderUiCall(item) ?? codemodeRenders(item);
    if (call == null) continue;
    final renderId = item.tool!.resultId;
    for (final m in call.messages) {
      final id = surfaceIdOf(m);
      if (id == null) continue;
      if (m.containsKey('createSurface')) {
        tracks[id] = (homeKey: item.key, renderId: renderId, messages: [m]);
      } else if (tracks[id] case final track?) {
        tracks[id] = (
          homeKey: track.homeKey,
          renderId: renderId,
          messages: [...track.messages, m],
        );
      }
    }
  }
  return tracks;
}

/// The messages of [messages] about surface [surfaceId].
List<Map<String, Object?>> messagesFor(
  List<Map<String, Object?>> messages,
  String surfaceId,
) => [
  for (final m in messages)
    if (surfaceIdOf(m) == surfaceId) m,
];

/// What **Pin to Home** stores: the surface's components as upstream writes them
/// (`ComponentModel.toJson()`: v1.0 keys, `@`-prefixed metadata kept) and its current data
/// model, the user's edits included (upstream-a2ui.md P3 "Surface storage").
UiSurfaceInput pinInput(
  SurfaceModel model,
  String surfaceId,
  String conversationId,
) => UiSurfaceInput(
  catalogId: model.defaultCatalog?.id ?? '',
  componentsJson: jsonEncode([
    for (final c in model.componentsModel.all) c.toJson(),
  ]),
  dataJson: jsonEncode(model.dataModel.get('/') ?? const {}),
  surfaceKey: surfaceId,
  // A pin always names its conversation (Rust refuses one without): its actions go there.
  conversationId: conversationId,
);

/// Under a surface that takes no input ([InlineSurface.inert]).
const inertSurfaceLine = 'Jump to latest to use this.';

/// One surface from one call's messages, in an AgentContentFrame, with a Pin button outside the frame.
///
/// The button is PiDroid chrome under the frame: it pins the surface as it is now, then
/// shows `Pinned to Home`, or the error Rust gives (a component its schema refuses, a full
/// Home). The surface is kept alive while scrolled out of the feed, so what the user typed
/// stays.
class InlineSurface extends StatefulWidget {
  const InlineSurface({
    super.key,
    required this.surfaceId,
    required this.messages,
    required this.conversationId,
    required this.gateway,
    required this.renderId,
    this.inert = false,
  });

  /// The conversation is shown at an earlier part, after which the surface may have been
  /// changed or removed: it takes no input, and sends nothing.
  final bool inert;

  final String surfaceId;

  /// The newest render of the surface, its `render_ui` result's entry id (its renderer
  /// errors name it).
  final String? renderId;

  /// The surface's messages: its create and every later update or delete ([surfaceTracks];
  /// those about [surfaceId] are used). Messages appended to them apply in place
  /// ([SurfaceView]); after a delete it shows `Removed`, with no Pin button.
  final List<Map<String, Object?>> messages;
  final String conversationId;
  final Gateway gateway;

  @override
  State<InlineSurface> createState() => _InlineSurfaceState();
}

class _InlineSurfaceState extends State<InlineSurface>
    with AutomaticKeepAliveClientMixin {
  bool _pinning = false;

  /// Home has a pin for this surface (same conversation and surface key). Home's stream
  /// sends the current pins on listen, then each change (a pin here, an unpin on Home), so
  /// it is right after a reload; until its first event the row shows the Pin button.
  bool _pinned = false;
  StreamSubscription<List<UiSurface>>? _homeSub;

  @override
  bool get wantKeepAlive => true;

  @override
  void initState() {
    super.initState();
    _watchHome();
  }

  @override
  void didUpdateWidget(InlineSurface oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.gateway != widget.gateway) _watchHome();
  }

  void _watchHome() {
    _homeSub?.cancel();
    _homeSub = widget.gateway.home().listen((pins) {
      final pinned = pins.any(
        (p) =>
            p.surfaceKey == widget.surfaceId &&
            (p.conversationId ?? '') == widget.conversationId,
      );
      if (mounted && pinned != _pinned) setState(() => _pinned = pinned);
    }, onError: (Object _) {});
  }

  @override
  void dispose() {
    _homeSub?.cancel();
    super.dispose();
  }

  Future<void> _pin(SurfaceModel<ComponentImplementation> model) async {
    setState(() => _pinning = true);
    final messenger = ScaffoldMessenger.maybeOf(context);
    String text;
    try {
      await widget.gateway.pinSurface(
        pinInput(model, widget.surfaceId, widget.conversationId),
      );
      text = 'Pinned to Home';
      // At once; Home's next push confirms it (or an unpin there flips it back).
      if (mounted) _pinned = true;
    } on UiError catch (e) {
      text = e.message;
    } on Object {
      // Not Rust's refusal (e.g. the bridge failed): a fixed message.
      text = "Couldn't pin to Home.";
    } finally {
      if (mounted) setState(() => _pinning = false);
    }
    if (!mounted) return;
    messenger?.showSnackBar(SnackBar(content: Text(text)));
  }

  @override
  Widget build(BuildContext context) {
    super.build(context);
    final surface = SurfaceView(
      messages: messagesFor(widget.messages, widget.surfaceId),
      surfaceKey: widget.surfaceId,
      conversationId: widget.conversationId.isEmpty
          ? null
          : widget.conversationId,
      forwardErrors: !widget.inert,
      renderId: widget.renderId,
      footer: (model) => Align(
        alignment: AlignmentDirectional.centerStart,
        child: _pinned
            ? TextButton.icon(
                onPressed: null,
                icon: const Icon(Icons.push_pin),
                label: const Text('Pinned to Home'),
              )
            : TextButton.icon(
                onPressed: _pinning ? null : () => _pin(model),
                icon: const Icon(Icons.push_pin_outlined),
                label: const Text('Pin to Home'),
              ),
      ),
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        IgnorePointer(
          ignoring: widget.inert,
          child: ExcludeFocus(excluding: widget.inert, child: surface),
        ),
        if (widget.inert)
          Text(inertSurfaceLine, style: Theme.of(context).textTheme.bodySmall),
      ],
    );
  }
}
