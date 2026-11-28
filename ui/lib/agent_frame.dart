// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

/// The box around everything an agent draws (an A2UI surface, a feed row): clipped, inset
/// 8 dp, with an `outlineVariant` border. Agent content cannot paint outside it, so it can
/// never draw over a trusted frame's edge or badge.
///
/// Its height is capped at [agentFrameMaxHeight] (Global Constraints: `min(560 dp, 60 % of
/// the screen height)`); taller content scrolls inside the box, so the box's border and the
/// trusted chrome around it stay on screen (the Flutter pattern for content that may not
/// fit: a bounded [SingleChildScrollView], api.flutter.dev `SingleChildScrollView`).
class AgentContentFrame extends StatefulWidget {
  const AgentContentFrame({super.key, required this.child});

  final Widget child;

  @override
  State<AgentContentFrame> createState() => _AgentContentFrameState();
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
      decoration: BoxDecoration(
        border: Border.all(color: Theme.of(context).colorScheme.outlineVariant),
        borderRadius: radius,
      ),
      child: ConstrainedBox(
        constraints: BoxConstraints(maxHeight: agentFrameMaxHeight(context)),
        child: ClipRRect(
          borderRadius: radius,
          child: Scrollbar(
            controller: _scroll,
            child: SingleChildScrollView(
              controller: _scroll,
              padding: const EdgeInsets.all(8),
              child: widget.child,
            ),
          ),
        ),
      ),
    );
  }
}
