/// Scrolling the conversation feed, a reversed `ListView.separated`, to one of its rows, and
/// holding it there while the conversation goes on.
library;

import 'package:flutter/rendering.dart';
import 'package:material_ui/material_ui.dart';

/// The message to open a conversation at: the item keyed [entryId].
typedef FeedTarget = ({String conversationId, String entryId});

/// The quiet tint of the message a search opened at, while [on]. Every prompt and reply has
/// one, so that a row keeps its state as the tint comes and goes.
class MatchTint extends StatelessWidget {
  const MatchTint({super.key, required this.on, required this.child});

  final bool on;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final color = Theme.of(context).colorScheme.tertiaryContainer;
    return AnimatedContainer(
      duration: const Duration(milliseconds: 400),
      decoration: BoxDecoration(
        color: color.withValues(alpha: on ? 0.5 : 0),
        borderRadius: BorderRadius.circular(8),
      ),
      child: child,
    );
  }
}

/// How far below the top of the feed [FeedScrollController.reveal] puts a row: room for
/// about a line of the row before it.
const _peek = 40.0;

/// The most frames [FeedScrollController.reveal] takes to build the row it is after.
const _maxJumps = 40;

class FeedScrollController extends ScrollController {
  @override
  ScrollPosition createScrollPosition(
    ScrollPhysics physics,
    ScrollContext context,
    ScrollPosition? oldPosition,
  ) => _FeedPosition(
    physics: physics,
    context: context,
    oldPosition: oldPosition,
  );

  _FeedPosition? get _feed => hasClients ? position as _FeedPosition : null;

  /// Keeps the rows on screen where they are as others come and go around them, until
  /// [release], also when they are at the newest end.
  void holdRows() => _feed?.holdRows();

  /// Lets the feed follow its newest row again.
  void release() => _feed?.release();

  /// Goes to the newest end and follows it.
  void follow() {
    release();
    final feed = _feed;
    feed?.jumpTo(feed.minScrollExtent);
  }

  /// Whether some of the list's child [index] is on screen.
  bool showing(int index) => _feed?.showing(index) != null;

  /// Whether the feed, at its newest end, shows the list's child [index] without its start:
  /// it is taller than the feed.
  bool cutsOff(int index) {
    final feed = _feed;
    if (feed == null || feed.pixels > feed.minScrollExtent) return false;
    final row = feed.showing(index);
    return row != null && row.size.height > feed.viewportDimension;
  }

  /// The user has taken the feed: from here a viewport resize keeps its bottom edge, as in
  /// any reversed list, not the row [reveal] put at its top.
  void touched() => _feed?._pinnedTop = false;

  /// Scrolls until the list's child [index] (0 is the newest) starts near the top of the
  /// feed, then holds it there as rows below it arrive or grow, until [release], and as the
  /// viewport resizes (the keyboard), until [touched].
  ///
  /// A lazy list knows where only its built rows are, so this jumps by their average extent,
  /// within the bounds the earlier jumps found, until the row is built. [index] is asked
  /// again after each frame, as rows come and go; null gives up. False if the row was not
  /// reached.
  Future<bool> reveal(int? Function() index) async {
    release();
    var low = 0.0;
    var high = double.infinity;
    for (var jump = 0; jump < _maxJumps; jump++) {
      final feed = _feed;
      final target = index();
      final list = feed?.list;
      if (feed == null || target == null || list == null) return false;
      final first = list.firstChild;
      final last = list.lastChild;
      if (first != null && last != null) {
        final from = list.indexOf(first);
        final to = list.indexOf(last);
        if (target >= from && target <= to) {
          var child = first;
          while (list.indexOf(child) != target) {
            child = list.childAfter(child)!;
          }
          await _show(feed, child);
          return true;
        }
        final start = list.childScrollOffset(first)!;
        final end = list.childScrollOffset(last)! + last.size.height;
        final extent = (end - start) / (to - from + 1);
        double next;
        if (target > to) {
          low = feed.pixels;
          next = end + (target - to) * extent;
        } else {
          high = feed.pixels;
          next = start - (from - target) * extent;
        }
        if (high.isFinite && (next <= low || next >= high)) {
          next = (low + high) / 2;
        }
        feed.jumpWithin(next);
      }
      await WidgetsBinding.instance.endOfFrame;
    }
    return false;
  }

  Future<void> _show(_FeedPosition feed, RenderBox row) async {
    await feed.ensureVisible(row, alignment: 1);
    await WidgetsBinding.instance.endOfFrame;
    if (!row.attached) return;
    final viewport = RenderAbstractViewport.of(row) as RenderBox;
    final top = row.localToGlobal(Offset.zero, ancestor: viewport).dy;
    feed.jumpWithin(feed.pixels + _peek - top);
    feed._pinnedTop = true;
    await WidgetsBinding.instance.endOfFrame;
    feed.keep();
  }
}

/// A scroll position that can keep the rows on screen where they are: as a layout moves them
/// in the list, it scrolls by as much within that layout.
class _FeedPosition extends ScrollPositionWithSingleContext {
  _FeedPosition({
    required super.physics,
    required super.context,
    super.oldPosition,
  });

  /// The rows on screen while holding, the highest first, with their offsets in the list.
  /// More than one, as rows may be replaced, or pushed too far off to stay built.
  List<(RenderBox, double)>? _held;

  /// A viewport resize keeps what is at the top of the feed, not what is at its bottom.
  bool _pinnedTop = false;

  /// The list's sliver.
  RenderSliverMultiBoxAdaptor? get list {
    RenderSliverMultiBoxAdaptor? found;
    void visit(RenderObject o) {
      if (found != null) return;
      if (o is RenderSliverMultiBoxAdaptor) {
        found = o;
      } else {
        o.visitChildren(visit);
      }
    }

    final root = context.storageContext.findRenderObject();
    if (root != null) visit(root);
    return found;
  }

  /// The list's child [index] when some of it is on screen.
  RenderBox? showing(int index) {
    final sliver = list;
    if (sliver == null) return null;
    for (
      var child = sliver.firstChild;
      child != null;
      child = sliver.childAfter(child)
    ) {
      if (sliver.indexOf(child) != index) continue;
      final offset = sliver.childScrollOffset(child);
      final shows =
          offset != null &&
          offset < pixels + viewportDimension &&
          offset + child.size.height > pixels;
      return shows ? child : null;
    }
    return null;
  }

  void jumpWithin(double to) =>
      jumpTo(to.clamp(minScrollExtent, maxScrollExtent));

  void holdRows() => _held = _onScreen();

  /// At the newest end there is nothing to hold: the feed follows.
  void keep() => _held = pixels > minScrollExtent ? _onScreen() : null;

  void release() {
    _held = null;
    _pinnedTop = false;
  }

  List<(RenderBox, double)> _onScreen() {
    final rows = <(RenderBox, double)>[];
    final sliver = list;
    if (sliver == null) return rows;
    for (
      var child = sliver.firstChild;
      child != null;
      child = sliver.childAfter(child)
    ) {
      final offset = sliver.childScrollOffset(child);
      // The odd children are the gaps between the rows.
      if (offset != null &&
          sliver.indexOf(child).isEven &&
          offset >= pixels &&
          offset < pixels + viewportDimension) {
        rows.insert(0, (child, offset));
      }
    }
    return rows;
  }

  /// How far the highest held row that is still built has moved in the list.
  double _moved() {
    final sliver = list;
    if (sliver == null) return 0;
    final built = <RenderBox>{};
    for (
      var child = sliver.firstChild;
      child != null;
      child = sliver.childAfter(child)
    ) {
      built.add(child);
    }
    for (final (row, offset) in _held!) {
      if (!built.contains(row)) continue;
      final now = sliver.childScrollOffset(row);
      if (now != null) return now - offset;
    }
    return 0;
  }

  @override
  bool applyViewportDimension(double viewportDimension) {
    // At the newest end the feed follows that end.
    if (_pinnedTop && hasViewportDimension && pixels > minScrollExtent) {
      // The viewport is in layout, and reads the corrected offset next.
      correctBy(this.viewportDimension - viewportDimension);
    }
    return super.applyViewportDimension(viewportDimension);
  }

  @override
  bool applyContentDimensions(double minScrollExtent, double maxScrollExtent) {
    if (_held != null) {
      final moved = _moved();
      if (moved.abs() > 0.5) {
        correctBy(moved);
        _held = _onScreen();
        // Lays the viewport out again at the corrected offset.
        return false;
      }
      _held = _onScreen();
    }
    return super.applyContentDimensions(minScrollExtent, maxScrollExtent);
  }
}
