import 'package:material_ui/material_ui.dart';

import '../agent_frame.dart';
import '../gateway/gateway.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import 'joined_blocks.dart';

/// Said when a piece of a message's text cannot be read.
const fullTextFailed = "Couldn't load the text.";

/// The whole text behind a cut view, whose pieces [read] gives: full screen, read a
/// piece at a time as it is scrolled to and drawn a block at a time ([JoinedText]), so that its
/// size costs only what is looked at. Plain, not Markdown, which would take too long to lay out
/// at this size. The text is not the app's (F14), so it sits in an agent content frame.
class FullTextPage extends StatefulWidget {
  const FullTextPage({super.key, required this.read});

  /// The piece of the text from an offset (0, or the last piece's [UiEntryText.next]).
  final Future<UiEntryText> Function(int offset) read;

  @override
  State<FullTextPage> createState() => _FullTextPageState();
}

class _FullTextPageState extends State<FullTextPage> {
  final _text = JoinedText();

  /// The offset of the next piece; null once the last one is read.
  int? _next = 0;
  bool _loading = false;
  bool _failed = false;

  Future<void> _load() async {
    final offset = _next;
    if (offset == null || _loading) return;
    _loading = true;
    try {
      final piece = await widget.read(offset);
      if (!mounted) return;
      setState(() {
        _text.add(piece.text);
        _next = piece.next;
      });
    } on UiError {
      if (mounted) setState(() => _failed = true);
    } finally {
      _loading = false;
    }
  }

  /// Cuts [_text] for a [width] and for how a [Text] of [style] draws in [context].
  void _fit(BuildContext context, double width, TextStyle style) {
    final defaults = DefaultTextStyle.of(context);
    final direction = Directionality.of(context);
    final scaler = MediaQuery.textScalerOf(context);
    final locale = Localizations.maybeLocaleOf(context);
    final height = DefaultTextHeightBehavior.maybeOf(context);
    final drawn = MediaQuery.boldTextOf(context)
        ? style.merge(const TextStyle(fontWeight: FontWeight.bold))
        : style;
    _text.fit(
      layout: (drawn, direction, scaler, locale, height),
      width: width,
      painter: (text) => TextPainter(
        text: TextSpan(text: text, style: drawn),
        textDirection: direction,
        textScaler: scaler,
        locale: locale,
        textWidthBasis: defaults.textWidthBasis,
        textHeightBehavior: height,
      ),
    );
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: AppBar(title: const Text('Full text')),
    body: SafeArea(
      child: SelectionArea(
        child: CustomScrollView(
          slivers: [
            // No frame until there is something to put in it.
            if (_next != 0)
              SliverPadding(
                padding: const EdgeInsets.all(12),
                sliver: AgentContentSliverFrame(
                  sliver: SliverLayoutBuilder(
                    builder: (context, constraints) {
                      final style = DefaultTextStyle.of(context).style;
                      _fit(context, constraints.crossAxisExtent, style);
                      return SliverList.builder(
                        itemCount: _text.length,
                        itemBuilder: (context, i) =>
                            JoinedBlock(_text[i], style: style),
                      );
                    },
                  ),
                ),
              ),
            // The app's own words and progress, outside the frame.
            if (_failed)
              const SliverToBoxAdapter(
                child: Padding(
                  padding: EdgeInsets.all(16),
                  child: Text(fullTextFailed, textAlign: TextAlign.center),
                ),
              )
            else if (_next != null)
              SliverLayoutBuilder(
                builder: (context, constraints) {
                  if (constraints.remainingCacheExtent == 0) {
                    return const SliverToBoxAdapter();
                  }
                  // The end of what is read is in view: the next piece.
                  _load();
                  return const SliverToBoxAdapter(
                    child: Padding(
                      padding: EdgeInsets.all(16),
                      child: Center(child: CircularProgressIndicator()),
                    ),
                  );
                },
              ),
          ],
        ),
      ),
    ),
  );
}

/// **Show all** for an item whose text the feed cut: opens [FullTextPage].
class ShowAllButton extends StatelessWidget {
  const ShowAllButton({
    super.key,
    required this.gateway,
    required this.itemKey,
  });

  final Gateway gateway;
  final String itemKey;

  @override
  Widget build(BuildContext context) => Align(
    alignment: AlignmentDirectional.centerStart,
    child: TextButton(
      onPressed: () => Navigator.of(context).push(
        MaterialPageRoute<void>(
          builder: (_) => FullTextPage(
            read: (offset) => gateway.entryText(itemKey, offset),
          ),
        ),
      ),
      child: const Text('Show all'),
    ),
  );
}
