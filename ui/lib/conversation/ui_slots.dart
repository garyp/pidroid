import 'dart:async';

// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../app_catalog.dart';
import '../catalog.dart';
import '../gateway/gateway.dart';
import '../home/surface_view.dart';
import '../src/rust/ui/api/types.dart';
import 'model_picker.dart' show showModelPicker;

/// The tallest one slot surface gets; taller content scrolls inside its frame.
const slotSurfaceMaxHeight = 160.0;

/// The share of the screen's height a [UiSlotStack] may take before it scrolls.
const slotStackMaxFraction = 0.4;

/// Watches the slots of [conversationId] and the live state (for the app's `/app` data),
/// and builds [builder] with the newest of each; `slots` is null until the first push.
class UiSlotsBuilder extends StatefulWidget {
  const UiSlotsBuilder({
    super.key,
    required this.gateway,
    required this.conversationId,
    required this.builder,
  });

  final Gateway gateway;
  final String conversationId;
  final Widget Function(BuildContext context, UiSlots? slots, UiLive? live)
  builder;

  @override
  State<UiSlotsBuilder> createState() => _UiSlotsBuilderState();
}

class _UiSlotsBuilderState extends State<UiSlotsBuilder> {
  StreamSubscription<UiSlots>? _slotsSub;
  StreamSubscription<UiLive>? _liveSub;
  UiSlots? _slots;
  UiLive? _live;

  @override
  void initState() {
    super.initState();
    _subscribe();
  }

  @override
  void didUpdateWidget(UiSlotsBuilder old) {
    super.didUpdateWidget(old);
    if (old.gateway != widget.gateway ||
        old.conversationId != widget.conversationId) {
      _cancel();
      _slots = null;
      _subscribe();
    }
  }

  void _subscribe() {
    _slotsSub = widget.gateway
        .uiSlots(widget.conversationId)
        .listen((s) => setState(() => _slots = s), onError: (Object _) {});
    _liveSub = widget.gateway.live().listen(
      (l) => setState(() => _live = l),
      onError: (Object _) {},
    );
  }

  void _cancel() {
    unawaited(_slotsSub?.cancel());
    unawaited(_liveSub?.cancel());
  }

  @override
  void dispose() {
    _cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => widget.builder(context, _slots, _live);
}

/// The status row: the `statusLine` surface when there is one, else the `status` segments
/// side by side, each sharing the width and cut to one line's height; nothing (no height)
/// when both are empty.
class UiSlotRow extends StatelessWidget {
  const UiSlotRow({
    super.key,
    required this.slots,
    required this.conversationId,
    this.live,
  });

  final UiSlots? slots;
  final String conversationId;
  final UiLive? live;

  /// Whether [slots] has a surface for the row.
  static bool hasContent(UiSlots? slots) =>
      slots != null && (slots.statusLine != null || slots.status.isNotEmpty);

  @override
  Widget build(BuildContext context) {
    final s = slots;
    if (s == null || !hasContent(s)) return const SizedBox.shrink();
    final line = s.statusLine;
    final surfaces = line != null ? [line] : s.status;
    // One line high (a touch target's height, scaled with the user's font size, plus the
    // frame's padding): a taller segment is cut, and scrolls inside its frame. Flutter text
    // in a surface does not take its line limit from the host, so the height is the limit.
    final oneLine =
        MediaQuery.textScalerOf(context).scale(kMinInteractiveDimension) + 16;
    return Padding(
      padding: const EdgeInsets.fromLTRB(12, 8, 12, 0),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          for (final surface in surfaces)
            Flexible(
              child: UiSlotSurfaceView(
                key: ValueKey('${surface.ext}/${surface.key}'),
                surface: surface,
                conversationId: conversationId,
                live: live,
                maxHeight: oneLine,
              ),
            ),
        ],
      ),
    );
  }
}

/// A column of slot surfaces (widgets above or below the composer): each at most
/// [slotSurfaceMaxHeight] tall, the whole scrolling beyond [slotStackMaxFraction] of the
/// screen's height; nothing (no height) when [surfaces] is empty.
class UiSlotStack extends StatelessWidget {
  const UiSlotStack({
    super.key,
    required this.surfaces,
    required this.conversationId,
    this.live,
  });

  final List<UiSlotSurface> surfaces;
  final String conversationId;
  final UiLive? live;

  @override
  Widget build(BuildContext context) {
    if (surfaces.isEmpty) return const SizedBox.shrink();
    return ConstrainedBox(
      constraints: BoxConstraints(
        maxHeight: MediaQuery.sizeOf(context).height * slotStackMaxFraction,
      ),
      child: SingleChildScrollView(
        padding: const EdgeInsets.fromLTRB(12, 8, 12, 0),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          spacing: 8,
          children: [
            for (final surface in surfaces)
              UiSlotSurfaceView(
                key: ValueKey('${surface.ext}/${surface.key}'),
                surface: surface,
                conversationId: conversationId,
                live: live,
              ),
          ],
        ),
      ),
    );
  }
}

/// One slot surface, in its frame and capped at [slotSurfaceMaxHeight]. Its taps go to the
/// agent under the surface key `slot:<slot>:<ext>:<key>`; `/app` carries the conversation's
/// model, context and folder from [live] ([appData]).
class UiSlotSurfaceView extends StatefulWidget {
  const UiSlotSurfaceView({
    super.key,
    required this.surface,
    required this.conversationId,
    this.live,
    this.maxHeight = slotSurfaceMaxHeight,
  });

  final UiSlotSurface surface;
  final String conversationId;
  final UiLive? live;

  /// The surface's height cap; taller content scrolls inside its frame.
  final double maxHeight;

  @override
  State<UiSlotSurfaceView> createState() => _UiSlotSurfaceViewState();
}

class _UiSlotSurfaceViewState extends State<UiSlotSurfaceView> {
  /// The surface as a stored one, so [SurfaceView] checks it whole and keys its taps by it.
  UiSurface get _stored {
    final s = widget.surface;
    return UiSurface(
      id: s.key,
      catalogId: s.catalogId,
      componentsJson: s.componentsJson,
      dataJson: s.dataJson,
      surfaceKey: 'slot:${s.slot}:${s.ext}:${s.key}',
      conversationId: widget.conversationId,
    );
  }

  void _openModelPicker() {
    final services = SurfaceServices.of(context);
    showModelPicker(
      context,
      services.gateway,
      services.host,
      widget.conversationId,
      widget.live?.agent,
    );
  }

  @override
  Widget build(BuildContext context) => ConstrainedBox(
    constraints: BoxConstraints(maxHeight: widget.maxHeight),
    child: SurfaceView(
      surface: _stored,
      openModelPicker: _openModelPicker,
      appData: appData(widget.live?.agent, busy: widget.live?.busy ?? false),
    ),
  );
}
