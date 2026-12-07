import 'dart:async';

// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';

/// The arming delay of a trusted card's answer buttons (W3 C2, Decision 14).
class Arming {
  Arming._();

  /// How long a card must have been fully on screen before its buttons take a tap.
  static const delay = Duration(milliseconds: 600);
}

/// Builds a trusted card whose answer buttons are disabled until the card has been fully on
/// screen for [Arming.delay] (W3 C2): a card that appears under a finger, or slides in under a
/// tap, does not take that tap.
///
/// "Fully on screen" is checked after each frame against the screen and every enclosing
/// viewport (no visibility package): the card's whole box shows, or, for a card taller than
/// the space it scrolls in, it fills that space. A card in a hidden tab ([Visibility.of]) or
/// under another route ([ModalRoute.isCurrentOf]) is not on screen. The check runs only on
/// frames that happen anyway; it never schedules one.
///
/// Once armed, the card stays armed until [contentKey] changes (Decision 14): each card builds
/// it from Rust's fields, never from local choices such as the duration, so picking a duration,
/// scrolling, rotation and the keyboard do not re-arm it; a change the user did not cause does.
class ArmedButtons extends StatefulWidget {
  const ArmedButtons({
    super.key,
    required this.contentKey,
    required this.builder,
  });

  /// What the card shows, as Rust sent it; compared with `==`.
  final Object contentKey;

  /// Builds the card; `armed` is false while its answer buttons must stay disabled.
  final Widget Function(BuildContext context, bool armed) builder;

  @override
  State<ArmedButtons> createState() => _ArmedButtonsState();
}

class _ArmedButtonsState extends State<ArmedButtons> {
  bool _armed = false;

  /// Counting down to [_armed], from a frame in which the card was fully on screen.
  Timer? _countdown;

  /// A post-frame check is registered and has not run yet.
  bool _checkPending = false;

  /// Not in a hidden tab and on the current route (read in [build]).
  bool _onStage = true;

  @override
  void initState() {
    super.initState();
    _watch();
  }

  @override
  void didUpdateWidget(ArmedButtons old) {
    super.didUpdateWidget(old);
    if (old.contentKey != widget.contentKey) {
      // A change the user did not cause: look again before answering.
      _countdown?.cancel();
      _countdown = null;
      _armed = false;
      _watch();
    }
  }

  @override
  void dispose() {
    _countdown?.cancel();
    super.dispose();
  }

  /// Checks after every frame until armed.
  void _watch() {
    if (_armed || _checkPending) return;
    _checkPending = true;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      _checkPending = false;
      if (!mounted || _armed) return;
      if (_fullyShown()) {
        _countdown ??= Timer(Arming.delay, () {
          if (!mounted) return;
          setState(() => _armed = true);
        });
      } else {
        // Gone partly off screen before arming: the count starts again.
        _countdown?.cancel();
        _countdown = null;
      }
      _watch();
    });
  }

  /// The card's box shows whole, or fills the space it is clipped to.
  bool _fullyShown() {
    if (!_onStage) return false;
    final box = context.findRenderObject();
    if (box is! RenderBox || !box.attached || !box.hasSize) return false;
    final card = MatrixUtils.transformRect(
      box.getTransformTo(null),
      Offset.zero & box.size,
    );
    // The screen: the root render view's logical size.
    RenderObject root = box;
    for (var up = root.parent; up != null; up = up.parent) {
      root = up;
    }
    var space = root is RenderView ? Offset.zero & root.size : Rect.largest;
    // Every enclosing viewport clips what shows.
    var viewport = RenderAbstractViewport.maybeOf(box.parent);
    while (viewport != null) {
      space = space.intersect(
        MatrixUtils.transformRect(
          viewport.getTransformTo(null),
          viewport.paintBounds,
        ),
      );
      viewport = RenderAbstractViewport.maybeOf(viewport.parent);
    }
    if (space.isEmpty || card.isEmpty) return false;
    final shown = card.intersect(space);
    if (shown.isEmpty) return false;
    const slack = 0.5;
    return shown.height + slack >= _min(card.height, space.height) &&
        shown.width + slack >= _min(card.width, space.width);
  }

  static double _min(double a, double b) => a < b ? a : b;

  @override
  Widget build(BuildContext context) {
    final onStage =
        Visibility.of(context) && (ModalRoute.isCurrentOf(context) ?? true);
    if (onStage != _onStage) {
      _onStage = onStage;
      _watch();
    }
    return widget.builder(context, _armed);
  }
}
