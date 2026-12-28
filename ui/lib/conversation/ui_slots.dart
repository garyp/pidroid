import 'dart:async';
import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../agent_frame.dart';
import '../app_catalog.dart';
import '../catalog.dart';
import '../gateway/gateway.dart';
import '../home/surface_view.dart';
import '../src/rust/ui/api/types.dart';
import 'model_picker.dart' show showModelPicker;

/// The tallest one slot surface gets; taller content scrolls inside its frame.
const slotSurfaceMaxHeight = 160.0;

/// The share of the screen's height a [UiSlotStack] may take before it scrolls, and of the
/// body's height ([UiCustomInputView.room]) a run's dialog may take.
const slotStackMaxFraction = 0.4;

/// The share of the room a [UiCustomInputView] takes at most. It stands in for the composer and
/// waits on the user, so it gets more than the slots: a question with a few choices and a text
/// field fits without scrolling.
const customInputMaxFraction = 0.5;

/// Below this height a [UiCustomInputView] scrolls whole, header included, rather than keep
/// its header over a scrolling frame.
const customInputSplitMinHeight = 120.0;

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
    // No conversation shown yet (an empty id): nothing to watch. Rust refuses an id that is not
    // a conversation's, and a refused watch reaches Dart as an unhandled error, not `onError`.
    if (widget.conversationId.isNotEmpty) {
      _slotsSub = widget.gateway
          .uiSlots(widget.conversationId)
          .listen((s) => setState(() => _slots = s), onError: (Object _) {});
    }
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
/// side by side; one line that scrolls sideways; nothing (no height) when both are empty.
/// Segments take their natural width, so a surface's row weights and stretching have no room
/// to share.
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
    // frame's border): a taller segment is cut, and scrolls inside its frame.
    final oneLine =
        MediaQuery.textScalerOf(context).scale(kMinInteractiveDimension) + 2;
    return Align(
      alignment: AlignmentDirectional.centerStart,
      // Its height is the row's, whatever the parent allows.
      heightFactor: 1,
      child: SingleChildScrollView(
        scrollDirection: Axis.horizontal,
        padding: const EdgeInsets.fromLTRB(12, 4, 12, 0),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          spacing: 4,
          children: [
            for (final surface in surfaces)
              UiSlotSurfaceView(
                key: ValueKey('${surface.ext}/${surface.key}'),
                surface: surface,
                conversationId: conversationId,
                live: live,
                maxHeight: oneLine,
                framePadding: const EdgeInsets.symmetric(horizontal: 4),
              ),
          ],
        ),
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
    this.framePadding = AgentContentFrame.defaultPadding,
  });

  final UiSlotSurface surface;
  final String conversationId;
  final UiLive? live;

  /// The surface's height cap; taller content scrolls inside its frame.
  final double maxHeight;

  /// The space between the frame and the surface.
  final EdgeInsets framePadding;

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
      framePadding: widget.framePadding,
      appData: appData(
        widget.live?.agent,
        conversationId: widget.conversationId,
        busy: widget.live?.busy ?? false,
        loaded: widget.live?.loaded ?? false,
      ),
    ),
  );
}

/// An extension run's dialog ([UiCustomInput]) in place of the composer: a trusted header
/// naming the extension Rust routed the run to, with Stop and Cancel buttons, over the run's
/// title and surface in an [AgentContentFrame]. Taps inside it go to the agent under the surface
/// key `custom:<run>:<n>`, and Rust takes the first as the dialog's answer; [onCancel] answers it
/// with nothing (the close button; the shell sends Android Back there too). [onStop] is the
/// composer's Stop, which the dialog hides: it cancels the conversation's runs (spec
/// docs/superpowers/specs/2026-12-17-pidroid-v2-phase8-extension-surfaces-design.md §5.6).
class UiCustomInputView extends StatefulWidget {
  const UiCustomInputView({
    super.key,
    required this.input,
    required this.conversationId,
    required this.onCancel,
    required this.room,
    this.onStop,
    this.live,
  });

  final UiCustomInput input;
  final String conversationId;
  final VoidCallback onCancel;
  final VoidCallback? onStop;
  final UiLive? live;

  /// The height the screen has for the chat, the composer and their slots (the Scaffold's
  /// body, which shrinks while the keyboard is up). The dialog takes at most
  /// [customInputMaxFraction] of it.
  final double room;

  @override
  State<UiCustomInputView> createState() => _UiCustomInputViewState();
}

class _UiCustomInputViewState extends State<UiCustomInputView> {
  /// Moves the surface, with what the user typed in it and the focus, between the two
  /// layouts of [build]: the keyboard opening or closing can switch them while the user types.
  final _surfaceKey = GlobalKey();

  void _openModelPicker(BuildContext context) {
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
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final UiCustomInputView(
      :input,
      :conversationId,
      :onCancel,
      :onStop,
      :live,
      :room,
    ) = widget;
    final title = input.title;
    final cap = room * customInputMaxFraction;
    final heading = '${input.asker} asks';
    final headingStyle = theme.textTheme.labelMedium;
    final header = Row(
      children: [
        Expanded(
          // Wraps: an extension's name is never cut off.
          child: Text(heading, style: headingStyle),
        ),
        if (onStop case final stop?)
          IconButton(
            icon: const Icon(Icons.stop),
            tooltip: 'Stop',
            onPressed: stop,
          ),
        IconButton(
          icon: const Icon(Icons.close),
          tooltip: 'Cancel',
          onPressed: onCancel,
        ),
      ],
    );
    Widget frame({required bool capped}) => AgentContentFrame(
      capped: capped,
      // A choice or Send below the fold must not look like the end of the question.
      alwaysShowScrollbar: true,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (title != null && title.isNotEmpty)
            Padding(
              padding: const EdgeInsets.only(bottom: 8),
              child: Text(title, style: theme.textTheme.titleSmall),
            ),
          SurfaceView(
            key: _surfaceKey,
            framed: false,
            surface: UiSurface(
              id: 'custom-${input.runId}-${input.n}',
              catalogId: input.catalogId,
              componentsJson: input.componentsJson,
              dataJson: input.dataJson,
              surfaceKey: 'custom:${input.runId}:${input.n}',
              conversationId: conversationId,
            ),
            openModelPicker: () => _openModelPicker(context),
            appData: appData(
              live?.agent,
              conversationId: conversationId,
              busy: live?.busy ?? false,
              loaded: live?.loaded ?? false,
            ),
          ),
        ],
      ),
    );
    const padding = EdgeInsets.fromLTRB(12, 4, 12, 8);
    return LayoutBuilder(
      builder: (context, constraints) {
        // How much taller than its buttons the wrapped heading makes the header.
        final buttons = onStop == null ? 1 : 2;
        final painter =
            TextPainter(
              text: TextSpan(
                text: heading,
                style: DefaultTextStyle.of(context).style.merge(headingStyle),
              ),
              textDirection: Directionality.of(context),
              textScaler: MediaQuery.textScalerOf(context),
            )..layout(
              maxWidth: math.max(
                0,
                constraints.maxWidth -
                    padding.horizontal -
                    buttons * kMinInteractiveDimension,
              ),
            );
        final extra = math.max(0, painter.height - kMinInteractiveDimension);
        painter.dispose();
        // Too little room for the header over a scrolling frame (landscape with the keyboard
        // up, or a long name at large text): the whole dialog scrolls inside the cap.
        if (cap - extra < customInputSplitMinHeight) {
          return ConstrainedBox(
            constraints: BoxConstraints(maxHeight: cap),
            child: SingleChildScrollView(
              padding: padding,
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [header, frame(capped: false)],
              ),
            ),
          );
        }
        // The header stays; the surface scrolls inside its frame.
        return ConstrainedBox(
          constraints: BoxConstraints(maxHeight: cap),
          child: Padding(
            padding: padding,
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                header,
                Flexible(child: frame(capped: true)),
              ],
            ),
          ),
        );
      },
    );
  }
}
