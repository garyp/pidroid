import 'package:material_ui/material_ui.dart';

/// The box around everything an agent draws (an A2UI surface, a feed row): clipped, inset
/// 8 dp, with an `outlineVariant` border. Agent content cannot paint outside it, so it can
/// never draw over a trusted frame's edge or badge.
///
/// The cap applies to boxes that forward actions (an A2UI surface; 1d-R8): their height is
/// at most [agentFrameMaxHeight] (`min(560 dp, 60 % of the screen height)`); taller content
/// scrolls inside the box, so the box's border and the trusted chrome around it stay on
/// screen (a bounded [SingleChildScrollView], api.flutter.dev `SingleChildScrollView`).
/// Text rows pass `capped: false`: the box sizes to its content and the feed scrolls.
class AgentContentFrame extends StatefulWidget {
  const AgentContentFrame({
    super.key,
    required this.child,
    this.capped = true,
    this.padding = defaultPadding,
    this.alwaysShowScrollbar = false,
  });

  static const defaultPadding = EdgeInsets.all(8);

  /// The space between the border and [child].
  final EdgeInsets padding;

  final Widget child;

  /// Whether the scrollbar of a [capped] box whose content overflows shows before any scroll.
  final bool alwaysShowScrollbar;

  /// Whether the height is capped and the content scrolls inside the box.
  final bool capped;

  @override
  State<AgentContentFrame> createState() => _AgentContentFrameState();
}

BoxDecoration _frameDecoration(BuildContext context) => BoxDecoration(
  border: Border.all(color: Theme.of(context).colorScheme.outlineVariant),
  borderRadius: const BorderRadius.all(Radius.circular(12)),
);

/// The border of an uncapped [AgentContentFrame] around a sliver, for content too long to
/// build at once.
class AgentContentSliverFrame extends StatelessWidget {
  const AgentContentSliverFrame({super.key, required this.sliver});

  final Widget sliver;

  @override
  Widget build(BuildContext context) => DecoratedSliver(
    decoration: _frameDecoration(context),
    sliver: SliverPadding(
      padding: AgentContentFrame.defaultPadding,
      sliver: sliver,
    ),
  );
}

/// The tallest an [AgentContentFrame] gets in [context]: `min(560, 0.6 × screen height)`.
double agentFrameMaxHeight(BuildContext context) {
  final screen = MediaQuery.sizeOf(context).height;
  return screen * 0.6 < 560 ? screen * 0.6 : 560;
}

class _AgentContentFrameState extends State<AgentContentFrame> {
  final _scroll = ScrollController();

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    const radius = BorderRadius.all(Radius.circular(12));
    return DecoratedBox(
      decoration: _frameDecoration(context),
      child: widget.capped
          ? ConstrainedBox(
              constraints: BoxConstraints(
                maxHeight: agentFrameMaxHeight(context),
              ),
              child: ClipRRect(
                borderRadius: radius,
                child: Scrollbar(
                  controller: _scroll,
                  thumbVisibility: widget.alwaysShowScrollbar,
                  child: SingleChildScrollView(
                    controller: _scroll,
                    padding: widget.padding,
                    child: widget.child,
                  ),
                ),
              ),
            )
          : ClipRRect(
              borderRadius: radius,
              child: Padding(padding: widget.padding, child: widget.child),
            ),
    );
  }
}
