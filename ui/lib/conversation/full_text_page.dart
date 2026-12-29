import 'package:material_ui/material_ui.dart';

import '../agent_frame.dart';
import '../gateway/gateway.dart';
import '../src/rust/ui/api.dart';

/// Said when a piece of a message's text cannot be read.
const fullTextFailed = "Couldn't load the text.";

/// The whole text of the item keyed [itemKey], whose text the feed cut: full screen, read a
/// piece at a time as it is scrolled to, so that its size costs only what is looked at. Plain,
/// not Markdown, which would take too long to lay out at this size. The text is the
/// conversation's (F14), so it sits in an [AgentContentFrame].
class FullTextPage extends StatefulWidget {
  const FullTextPage({super.key, required this.gateway, required this.itemKey});

  final Gateway gateway;
  final String itemKey;

  @override
  State<FullTextPage> createState() => _FullTextPageState();
}

class _FullTextPageState extends State<FullTextPage> {
  final _pieces = <String>[];

  /// The offset of the next piece; null once the last one is read.
  int? _next = 0;
  bool _loading = false;
  bool _failed = false;

  Future<void> _load() async {
    final offset = _next;
    if (offset == null || _loading) return;
    _loading = true;
    try {
      final piece = await widget.gateway.entryText(widget.itemKey, offset);
      if (!mounted) return;
      setState(() {
        _pieces.add(piece.text);
        _next = piece.next;
      });
    } on UiError {
      if (mounted) setState(() => _failed = true);
    } finally {
      _loading = false;
    }
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: AppBar(title: const Text('Full text')),
    body: SafeArea(
      child: ListView.builder(
        padding: const EdgeInsets.all(12),
        itemCount: _pieces.length + (_next == null && !_failed ? 0 : 1),
        itemBuilder: (context, i) {
          if (i < _pieces.length) {
            return AgentContentFrame(
              capped: false,
              child: SelectableText(_pieces[i]),
            );
          }
          if (_failed) {
            return const Padding(
              padding: EdgeInsets.all(16),
              child: Text(fullTextFailed, textAlign: TextAlign.center),
            );
          }
          // The end of what is read is in view: the next piece.
          _load();
          return const Padding(
            padding: EdgeInsets.all(16),
            child: Center(child: CircularProgressIndicator()),
          );
        },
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
          builder: (_) => FullTextPage(gateway: gateway, itemKey: itemKey),
        ),
      ),
      child: const Text('Show all'),
    ),
  );
}
