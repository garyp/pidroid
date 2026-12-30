import 'dart:math' as math;

import 'package:flutter/rendering.dart' show SelectedContent;

import 'package:material_ui/material_ui.dart';

import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import 'diff_text.dart';
import 'shield.dart';

/// The label over the file list of a diff of more than one file.
const jumpToFileLabel = 'Jump to file';

/// Under a file that was left out because PiDroid closed while comparing it (a row of kind `closed`).
const tryAgainLabel = 'Try again';

/// In place of a diff that has no row to show.
const noLinesDifferLine = 'No lines differ.';

/// A review's whole diff on a screen of its own. It only shows: the card stays the one place to
/// answer.
///
/// [digest] is the diff the card was built from. Rust refuses any other, so a change replaced
/// while the screen is open is never shown under this [title]: the screen says so instead.
class DiffScreen extends StatefulWidget {
  const DiffScreen({
    super.key,
    required this.of,
    required this.digest,
    required this.title,
    required this.gateway,
    required this.host,
  });

  final UiDiffOf of;
  final String digest;
  final String title;
  final Gateway gateway;

  /// Holds the overlay shield while the screen shows.
  final Host host;

  @override
  State<DiffScreen> createState() => _DiffScreenState();
}

class _DiffScreenState extends State<DiffScreen> {
  @override
  void initState() {
    super.initState();
    CardShield.acquire(widget.host);
  }

  @override
  void dispose() {
    CardShield.release(widget.host);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: AppBar(title: Text(widget.title)),
    body: SafeArea(
      child: DiffList(
        of: widget.of,
        digest: widget.digest,
        gateway: widget.gateway,
      ),
    ),
  );
}

/// A whole diff, however long, as a list of the chunks Rust spools it in. A chunk is fetched
/// when it comes near the screen and dropped when far from it. It fills the space it is given.
///
/// With no [digest], the diff is the one [of] names now. A new [of] needs a new key: nothing of
/// the other one may stay.
class DiffList extends StatefulWidget {
  const DiffList({
    super.key,
    required this.of,
    required this.gateway,
    this.digest,
    this.fileHeaders = true,
  });

  final UiDiffOf of;
  final String? digest;
  final Gateway gateway;

  /// Show the lines that name each file (a caller that names it already does not).
  final bool fileHeaders;

  @override
  State<DiffList> createState() => _DiffListState();
}

class _DiffListState extends State<DiffList> {
  /// The height of each chunk that has been laid out: a chunk fetched again takes its place at
  /// once, so the lines on screen do not move.
  final _heights = <int, double>{};

  /// The files read so far, a page at a time.
  final _files = <UiDiffFile>[];
  bool _moreFiles = true;
  bool _readingFiles = false;

  /// Goes up each time the diff is read anew: a page asked for before is not of this one.
  int _generation = 0;
  bool _listOpen = false;

  late String? _digest = widget.digest;
  int? _chunks;
  String? _error;

  /// The chunk the list starts from, and how often a file was jumped to: each jump makes the
  /// list again at its top.
  int _anchor = 0;
  int _jumps = 0;
  final _scroll = ScrollController(keepScrollOffset: false);

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  /// The files are read before the summary when the digest is known, so that a diff that was
  /// replaced is refused; else the summary gives the digest they are read with.
  Future<void> _load() async {
    if (_digest != null) await _readFiles();
    if (!mounted || _error != null) return;
    try {
      final summary = await widget.gateway.diffSummary(widget.of);
      if (!mounted) return;
      if (_digest == null) {
        _digest = summary.digest;
        await _readFiles();
      }
      if (mounted) setState(() => _chunks = summary.chunks.toInt());
    } on UiError catch (e) {
      _fail(e);
    }
  }

  /// Compares again what was left out, and reads the diff anew, from chunk [at] on: the ones before it are as they were.
  Future<void> _retry(int at) async {
    try {
      await widget.gateway.retryDiff(widget.of, _digest!);
    } on UiError catch (e) {
      _fail(e);
      return;
    }
    if (!mounted) return;
    setState(() {
      _heights.clear();
      _generation++;
      _files.clear();
      _moreFiles = true;
      _readingFiles = false;
      _listOpen = false;
      _digest = widget.digest;
      _chunks = null;
      _anchor = at;
      _jumps++;
    });
    await _load();
  }

  Future<void> _readFiles() async {
    if (_readingFiles || !_moreFiles) return;
    _readingFiles = true;
    final generation = _generation;
    try {
      final page = await widget.gateway.diffFiles(
        widget.of,
        _digest!,
        _files.length,
      );
      if (!mounted || generation != _generation) return;
      setState(() {
        _files.addAll(page);
        _moreFiles = page.isNotEmpty;
      });
    } on UiError catch (e) {
      if (generation == _generation) _fail(e);
    } finally {
      if (generation == _generation) _readingFiles = false;
    }
  }

  void _fail(UiError e) {
    if (mounted) setState(() => _error = e.message);
  }

  void _jump(UiDiffFile file) => setState(() {
    _anchor = file.firstChunk.toInt();
    _jumps++;
    _listOpen = false;
  });

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final chunks = _chunks;
    return switch ((_error, chunks)) {
      (final String error, _) => Padding(
        padding: const EdgeInsets.all(16),
        child: Text(
          error,
          style: theme.textTheme.bodyMedium?.copyWith(
            color: theme.colorScheme.error,
          ),
        ),
      ),
      (_, null) => const Center(child: CircularProgressIndicator()),
      (_, 0) => const Padding(
        padding: EdgeInsets.all(16),
        child: Text(noLinesDifferLine),
      ),
      (_, final int chunks) => Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (_files.length > 1) ..._fileList(context),
          Expanded(child: _list(chunks)),
        ],
      ),
    };
  }

  List<Widget> _fileList(BuildContext context) => [
    Align(
      alignment: AlignmentDirectional.centerStart,
      child: TextButton.icon(
        onPressed: () => setState(() => _listOpen = !_listOpen),
        icon: Icon(_listOpen ? Icons.expand_less : Icons.expand_more),
        label: const Text(jumpToFileLabel),
      ),
    ),
    if (_listOpen)
      ConstrainedBox(
        constraints: BoxConstraints(
          maxHeight: MediaQuery.sizeOf(context).height * 0.4,
        ),
        child: ListView.builder(
          shrinkWrap: true,
          itemCount: _files.length + (_moreFiles ? 1 : 0),
          itemBuilder: (context, i) {
            if (i == _files.length) {
              _readFiles();
              return const LinearProgressIndicator();
            }
            final file = _files[i];
            return ListTile(
              dense: true,
              title: Text(file.shown, textDirection: TextDirection.ltr),
              subtitle: Text(
                file.binary
                    ? file.change
                    : '${file.change}, +${file.added} −${file.removed}',
              ),
              onTap: () => _jump(file),
            );
          },
        ),
      ),
    const Divider(height: 1),
  ];

  /// Chunks from [_anchor] on, and the ones before it above: they grow upwards, so what is on
  /// screen stays where it is while they load.
  Widget _list(int chunks) {
    final anchor = math.min(_anchor, math.max(chunks - 1, 0));
    final center = ValueKey('diff-from-$anchor');
    Widget chunk(int n) => _Chunk(
      key: ValueKey(n),
      last: n == chunks - 1,
      heights: _heights,
      index: n,
      // The only chunk may hold nothing but the lines left out.
      emptyLine: chunks == 1 ? noLinesDifferLine : null,
      fetch: () async {
        final rows = await widget.gateway.diffChunk(widget.of, _digest!, n);
        return widget.fileHeaders
            ? rows
            : [
                for (final row in rows)
                  if (row.kind != 'header') row,
              ];
      },
      onError: _fail,
      onRetry: () => _retry(n),
    );
    // Left to right whatever the app's direction: a right-to-left character in the source
    // cannot reorder the lines around it.
    return Directionality(
      textDirection: TextDirection.ltr,
      child: SelectionArea(
        child: CustomScrollView(
          key: ValueKey(_jumps),
          controller: _scroll,
          center: center,
          slivers: [
            SliverList.builder(
              itemCount: anchor,
              itemBuilder: (_, i) => chunk(anchor - 1 - i),
            ),
            SliverList.builder(
              key: center,
              itemCount: chunks - anchor,
              itemBuilder: (_, i) => chunk(anchor + i),
            ),
          ],
        ),
      ),
    );
  }
}

class _Chunk extends StatefulWidget {
  const _Chunk({
    super.key,
    required this.index,
    required this.last,
    required this.heights,
    required this.fetch,
    required this.onError,
    required this.onRetry,
    this.emptyLine,
  });

  final String? emptyLine;
  final int index;
  final bool last;
  final Map<int, double> heights;
  final Future<List<UiDiffLine>> Function() fetch;
  final ValueChanged<UiError> onError;
  final Future<void> Function() onRetry;

  @override
  State<_Chunk> createState() => _ChunkState();
}

class _ChunkState extends State<_Chunk> {
  final _selection = _ChunkSelection();
  List<UiDiffLine>? _rows;
  bool _retrying = false;

  Future<void> _retry() async {
    setState(() => _retrying = true);
    await widget.onRetry();
  }

  @override
  void initState() {
    super.initState();
    _fetch();
  }

  @override
  void dispose() {
    _selection.dispose();
    super.dispose();
  }

  Future<void> _fetch() async {
    try {
      final rows = await widget.fetch();
      if (!mounted) return;
      setState(() => _rows = rows);
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) widget.heights[widget.index] = context.size!.height;
      });
    } on UiError catch (e) {
      if (mounted) widget.onError(e);
    }
  }

  @override
  Widget build(BuildContext context) {
    final rows = _rows;
    if (rows == null) {
      // A screen high while its height is unknown, so few chunks are asked for at once.
      return SizedBox(
        height:
            widget.heights[widget.index] ?? MediaQuery.sizeOf(context).height,
        child: const Center(child: CircularProgressIndicator()),
      );
    }
    _selection.last = widget.last;
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 12),
      child: rows.isEmpty && widget.emptyLine != null
          ? Text(widget.emptyLine!)
          : _text(rows),
    );
  }

  Widget _text(List<UiDiffLine> rows) {
    final text = SelectionContainer(
      delegate: _selection,
      child: DiffText.rows(rows),
    );
    // A file that was left out is alone in its chunk.
    if (!rows.any((row) => row.kind == 'closed')) return text;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        text,
        SelectionContainer.disabled(
          child: TextButton(
            onPressed: _retrying ? null : _retry,
            child: const Text(tryAgainLabel),
          ),
        ),
      ],
    );
  }
}

/// A selection that runs past the end of a chunk copies the line break between it and the next.
class _ChunkSelection extends StaticSelectionContainerDelegate {
  bool last = false;

  @override
  SelectedContent? getSelectedContent() {
    final content = super.getSelectedContent();
    final range = getSelection();
    if (content == null || range == null || last) return content;
    return math.max(range.startOffset, range.endOffset) == contentLength
        ? SelectedContent(plainText: '${content.plainText}\n')
        : content;
  }
}
