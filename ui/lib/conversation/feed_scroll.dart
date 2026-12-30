/// Scrolling the conversation feed, a reversed `CustomScrollView`, to one of its rows, and
/// keeping rows where they are while the conversation changes around them.
///
/// The view's `center` is one row (api.flutter.dev `CustomScrollView.center`: slivers before
/// it grow the other way from the slivers after it). That row's bottom edge stays at the same
/// scroll offset whatever comes or goes above and below it, so a page at either end moves
/// nothing on screen, and only the rows near the screen are built.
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

/// The most jumps [FeedScrollController.reveal] takes: the extents of rows not yet built are
/// estimates, so one jump may fall short.
const _maxJumps = 8;

/// Marks a feed row (a `MetaData` around it) with its id.
class FeedRow {
  const FeedRow(this.id);

  final String id;
}

/// A built row: how far its bottom edge is above the bottom of the feed, and its height.
typedef BuiltRow = ({String id, double up, double height});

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

  /// Whether the feed, when at its newest end, stays there as rows arrive below the centre
  /// row. Off while the conversation holds only an earlier part, or a page is being taken.
  set follow(bool follow) => _feed?.follow = follow;

  /// Whether some of row [id] is on screen.
  bool showing(String id) => _shown(id) != null;

  /// Whether the feed, at its newest end, shows row [id] without its start: it is taller than
  /// the feed.
  bool cutsOff(String id) {
    final feed = _feed;
    if (feed == null || feed.pixels > feed.minScrollExtent + 0.5) return false;
    final row = _shown(id);
    return row != null && row.height > feed.viewportDimension;
  }

  BuiltRow? _shown(String id) {
    final feed = _feed;
    if (feed == null) return null;
    return rows()
        .where(
          (r) =>
              r.id == id &&
              r.up < feed.viewportDimension &&
              r.up + r.height > 0,
        )
        .firstOrNull;
  }

  /// The user has taken the feed: from here a viewport resize keeps its bottom edge, as in
  /// any reversed list, not the row [reveal] put at its top.
  void touched() => _feed?.pinnedTop = false;

  /// The rows built now, the newest first, as last laid out.
  List<BuiltRow> rows() {
    final root = _feed?.context.storageContext.findRenderObject();
    if (root == null) return const [];
    RenderBox? viewport;
    final rows = <BuiltRow>[];
    void visit(RenderObject o) {
      if (o is RenderViewport) viewport = o;
      if (o is RenderMetaData && o.metaData is FeedRow && o.hasSize) {
        final bottom = o.localToGlobal(
          Offset(0, o.size.height),
          ancestor: viewport,
        );
        rows.add((
          id: (o.metaData as FeedRow).id,
          up: viewport!.size.height - bottom.dy,
          height: o.size.height,
        ));
        return;
      }
      // Kept-alive rows off screen are not laid out where they were.
      if (o is RenderSliverMultiBoxAdaptor) {
        for (
          var child = o.firstChild;
          child != null;
          child = o.childAfter(child)
        ) {
          visit(child);
        }
      } else {
        o.visitChildren(visit);
      }
    }

    visit(root);
    return rows..sort((a, b) => a.up.compareTo(b.up));
  }

  /// Scrolls so that the centre row's bottom edge is [up] above the bottom of the feed, for
  /// the layout that follows: called as the centre changes, before the view is built.
  void centerAt(double up) => _feed?.correctPixels(-up);

  /// Scrolls until row [id], the centre row or the one after it, starts near the top of the
  /// feed, where it stays as the viewport resizes (the keyboard), until [touched]. False if it
  /// is not built.
  Future<bool> reveal(String id) async {
    for (var jump = 0; jump < _maxJumps; jump++) {
      final feed = _feed;
      final row = rows().where((r) => r.id == id).firstOrNull;
      if (feed == null || row == null) return false;
      final top = feed.viewportDimension - row.up - row.height;
      final before = feed.pixels;
      feed.jumpTo(
        (before + _peek - top).clamp(
          feed.minScrollExtent,
          feed.maxScrollExtent,
        ),
      );
      feed.pinnedTop = true;
      await WidgetsBinding.instance.endOfFrame;
      if ((feed.pixels - before).abs() < 0.5) break;
    }
    return true;
  }
}

class _FeedPosition extends ScrollPositionWithSingleContext {
  _FeedPosition({
    required super.physics,
    required super.context,
    super.oldPosition,
  });

  /// See [FeedScrollController.follow].
  bool follow = true;

  /// A viewport resize keeps what is at the top of the feed, not what is at its bottom.
  bool pinnedTop = false;

  @override
  bool applyViewportDimension(double viewportDimension) {
    // At the newest end the feed follows that end.
    if (pinnedTop && hasViewportDimension && pixels > minScrollExtent) {
      // The viewport is in layout, and reads the corrected offset next.
      correctBy(this.viewportDimension - viewportDimension);
    }
    return super.applyViewportDimension(viewportDimension);
  }

  @override
  bool applyContentDimensions(double minScrollExtent, double maxScrollExtent) {
    // Below a centre row the newest end moves as rows arrive there.
    if (follow &&
        hasContentDimensions &&
        pixels <= this.minScrollExtent + 0.5 &&
        minScrollExtent < this.minScrollExtent - 0.5) {
      correctPixels(minScrollExtent);
      // Lays the viewport out again at the corrected offset.
      super.applyContentDimensions(minScrollExtent, maxScrollExtent);
      return false;
    }
    return super.applyContentDimensions(minScrollExtent, maxScrollExtent);
  }
}
