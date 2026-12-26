import 'dart:async';

import 'package:flutter/rendering.dart';
import 'package:material_ui/material_ui.dart';

import '../host.dart';
import 'shield.dart';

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
/// the space it scrolls in, it fills that space. A card with [armsAtEnd] taller than the space
/// counts instead only when its end (where the buttons are) shows and takes at least half of
/// the space. A card in a hidden tab ([Visibility.of]) or
/// under another route ([ModalRoute.isCurrentOf]) is not on screen, nor is one whose route is
/// still animating in, nor any card while the app is not resumed: an unfinished count stops
/// then, and starts again from the next frame in which the card is fully on screen. The check
/// runs only on frames that happen anyway; it schedules one only when the app comes back to the
/// front.
///
/// It also holds the overlay shield ([CardShield]) on [shieldHost] while the card is on stage
/// (its tab shows and its route is current), not merely while it is built: the shell keeps
/// hidden tabs built (Decision 15).
///
/// Once armed, the card stays armed until [contentKey] changes (Decision 14): each card builds
/// it from Rust's fields, never from local choices such as the duration, so picking a duration,
/// scrolling, rotation and the keyboard do not re-arm it; a change the user did not cause does.
class ArmedButtons extends StatefulWidget {
  const ArmedButtons({
    super.key,
    required this.contentKey,
    required this.builder,
    this.shieldHost,
    this.armsAtEnd = false,
  });

  /// A tall card arms only once its end, with the buttons, shows.
  final bool armsAtEnd;

  /// Where the card holds the overlay shield while it is on stage; `null`: no shield.
  final Host? shieldHost;

  /// What the card shows, as Rust sent it; compared with `==`.
  final Object contentKey;

  /// Builds the card; `armed` is false while its answer buttons must stay disabled. `tall`
  /// turns true, and stays so, once the card is taller than the space it scrolls in: the card
  /// may then add by its buttons what the user can no longer see.
  final Widget Function(BuildContext context, bool armed, bool tall) builder;

  @override
  State<ArmedButtons> createState() => _ArmedButtonsState();
}

class _ArmedButtonsState extends State<ArmedButtons>
    with WidgetsBindingObserver {
  bool _armed = false;

  /// The card has been taller than its space.
  bool _tall = false;

  /// The host this card holds the shield on now.
  Host? _held;

  /// The card's route, for its entrance animation.
  ModalRoute<Object?>? _route;

  /// Counting down to [_armed], from a frame in which the card was fully on screen.
  Timer? _countdown;

  /// A post-frame check is registered and has not run yet.
  bool _checkPending = false;

  /// Not in a hidden tab and on the current route ([didChangeDependencies]).
  bool _onStage = false;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _watch();
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _route = ModalRoute.of(context);
    _onStage =
        Visibility.of(context) && (ModalRoute.isCurrentOf(context) ?? true);
    _syncShield();
    _watch();
  }

  /// Holds the shield exactly while on stage.
  void _syncShield() {
    final want = _onStage ? widget.shieldHost : null;
    if (want == _held) return;
    if (want != null) CardShield.acquire(want);
    if (_held case final old?) CardShield.release(old);
    _held = want;
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state != AppLifecycleState.resumed) _stopCount();
    _watch();
    // Back in front: look again on the next frame, whether or not one was coming.
    if (state == AppLifecycleState.resumed && !_armed) {
      WidgetsBinding.instance.ensureVisualUpdate();
    }
  }

  void _stopCount() {
    _countdown?.cancel();
    _countdown = null;
  }

  @override
  void didUpdateWidget(ArmedButtons old) {
    super.didUpdateWidget(old);
    if (old.shieldHost != widget.shieldHost) _syncShield();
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
    WidgetsBinding.instance.removeObserver(this);
    _countdown?.cancel();
    if (_held case final old?) CardShield.release(old);
    _held = null;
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

  /// The card's box shows whole or, when taller than the space it is clipped to, fills it;
  /// with [ArmedButtons.armsAtEnd], a tall card shows its end instead.
  bool _fullyShown() {
    if (!_onStage) return false;
    // Not while the app is in the background or behind a system screen.
    final life = WidgetsBinding.instance.lifecycleState;
    if (life != null && life != AppLifecycleState.resumed) return false;
    // Not while its route or dialog is still coming in (scaled, faded).
    if (_route?.animation case final a?
        when a.status != AnimationStatus.completed) {
      return false;
    }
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
    const slack = 0.5;
    if (!_tall && card.height > space.height + slack) {
      // The buttons may move as the card adds to them: count from the frame after.
      setState(() => _tall = true);
      return false;
    }
    final shown = card.intersect(space);
    if (shown.isEmpty) return false;
    if (shown.width + slack < _min(card.width, space.width)) return false;
    final tall = card.height > space.height + slack;
    // Scrolled to its end, a tall card stops short of filling the space: padding or later
    // content shows below it.
    if (tall && widget.armsAtEnd) {
      return card.bottom <= space.bottom + slack &&
          shown.height >= space.height / 2;
    }
    return shown.height + slack >= _min(card.height, space.height);
  }

  static double _min(double a, double b) => a < b ? a : b;

  @override
  Widget build(BuildContext context) => widget.builder(context, _armed, _tall);
}
