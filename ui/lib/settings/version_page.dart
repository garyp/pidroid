import 'package:intl/intl.dart';
import 'package:material_ui/material_ui.dart';

import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import '../trusted/diff_text.dart';
import '../trusted/shield.dart';
import 'settings_page.dart';
import 'source_page.dart';

/// The button that runs a kept version.
const useVersionLabel = 'Use this version';

/// The button that tries a set-aside version again, and the dialog's.
const tryAgainLabel = 'Try again';

/// Shares the version's commits as a patch file: no account or network.
const sharePatchLabel = 'Share as a patch file';

/// The dialog's title when a set-aside version is tried again.
const retryTitle = 'Try this version again?';

/// What the dialog says trying again does, after why the version was set aside.
const retryNote =
    'PiDroid restarts its own code on this version. If it does not start, '
    'PiDroid sets it aside again and runs code that does.';

/// Under why a version was set aside: nothing in the Inbox reviews it, so this says what to do.
const setAsideLine =
    'PiDroid runs without it. If it still does not work, ask the assistant to '
    'make the change again.';

/// What an update did to a change.
const sameLinesLabel = 'Carried over unchanged';
const changedLabel = 'Changed in the update';
const alreadyPartLabel = 'Already part of PiDroid';
const unreadableLabel = 'Could not be read';

/// In place of a diff, for a side of a changed change that does not touch the file.
const notApprovedLine = 'The change you approved did not touch this file.';
const notNowLine = 'The change as it is now does not touch this file.';

/// What a change of kind made a file.
const _kindLabels = {
  'executable': 'now executable',
  'not_executable': 'no longer executable',
  'symlink': 'now a symbolic link',
  'file': 'now a regular file',
  'submodule': 'now a submodule',
};

/// The switch over a changed change's diff.
const asApprovedLabel = 'As you approved it';
const nowLabel = 'Now';

/// Under a file of a changed change that is not as the user approved it.
const differsLabel = 'Differs from what you approved';

/// Under a file that is not part of the code PiDroid runs.
const notRunLabel = 'Not run by PiDroid';

String _counted(int n, String one) => '$n $one${n == 1 ? '' : 's'}';

/// Settings → PiDroid's own code → a version: its state, what it changes (each change, and the
/// whole version against the release it is on) and the actions on it. The diffs are Rust's, read
/// from the stored commits; the messages are the agent's. Holds the overlay shield
/// ([CardShield]) on [host] while open: a tap changes the code PiDroid runs.
class VersionPage extends StatefulWidget {
  const VersionPage({
    super.key,
    required this.gateway,
    required this.host,
    required this.id,
    this.showChanged = false,
  });

  final Gateway gateway;
  final Host host;
  final int id;

  /// Open the changes an update changed, and scroll to the first.
  final bool showChanged;

  @override
  State<VersionPage> createState() => _VersionPageState();
}

class _VersionPageState extends State<VersionPage> {
  UiJsGeneration? _generation;
  UiJsVersion? _version;
  String? _error;
  String? _detailError;
  String? _shareError;
  bool _sharing = false;
  bool _busy = false;
  bool _trying = false;
  final _firstChanged = GlobalKey();

  @override
  void initState() {
    super.initState();
    CardShield.acquire(widget.host);
    _load();
    _loadDetail();
  }

  @override
  void dispose() {
    CardShield.release(widget.host);
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final list = await widget.gateway.jsGenerations();
      final found = list.where((g) => g.id == widget.id).firstOrNull;
      if (!mounted) return;
      setState(() {
        _generation = found;
        if (found == null) _error = 'That version is gone.';
      });
    } on UiError catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  Future<void> _loadDetail() async {
    try {
      final version = await widget.gateway.jsVersion(widget.id);
      if (!mounted) return;
      setState(() => _version = version);
      if (widget.showChanged) {
        WidgetsBinding.instance.addPostFrameCallback((_) {
          final first = _firstChanged.currentContext;
          if (first != null) Scrollable.ensureVisible(first);
        });
      }
    } on UiError catch (e) {
      if (mounted) setState(() => _detailError = e.message);
    }
  }

  Future<void> _switch(Future<void> Function() run) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await run();
    } on UiError catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
    final refusal = _error;
    await _load();
    if (mounted) {
      setState(() {
        _busy = false;
        _trying = false;
        _error = refusal ?? _error;
      });
    }
  }

  Future<void> _sharePatch() async {
    if (_sharing) return;
    setState(() {
      _sharing = true;
      _shareError = null;
    });
    String? failure;
    try {
      final file = await widget.gateway.exportJsPatch(widget.id);
      // Plain text, so that any app that takes text is offered.
      await widget.host.shareFile(file.path, 'text/plain');
    } on UiError catch (e) {
      failure = e.message;
    } on HostError catch (e) {
      if (!e.cancelled) failure = e.message;
    }
    if (mounted) {
      setState(() {
        _sharing = false;
        _shareError = failure;
      });
    }
  }

  Future<void> _offerRetry(String why) async {
    if (_busy) return;
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text(retryTitle),
        content: SingleChildScrollView(
          child: Text('It was set aside: $why\n\n$retryNote'),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text(tryAgainLabel),
          ),
        ],
      ),
    );
    if (ok != true || !mounted) return;
    setState(() => _trying = true);
    await _switch(() => widget.gateway.retryJsGeneration(widget.id));
  }

  @override
  Widget build(BuildContext context) {
    final g = _generation;
    final version = _version;
    final theme = Theme.of(context);
    final firstChanged = version?.changes.indexWhere(_toCheck);
    // The whole version's files cannot be listed past a change that cannot be read.
    final noFiles =
        version != null &&
        version.files.isEmpty &&
        version.changes.any((c) => c.moved == 'unreadable');
    return SectionScaffold(
      title: 'Version ${widget.id}',
      body: SingleChildScrollView(
        padding: const EdgeInsets.all(16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (_busy) ...[
              const LinearProgressIndicator(),
              const SizedBox(height: 8),
              const Text(switchingLine),
              const SizedBox(height: 8),
            ],
            if (version != null)
              Text(
                'On PiDroid ${version.release}',
                style: theme.textTheme.titleMedium,
              ),
            if (g != null) ...[
              Text(_state(g)),
              const SizedBox(height: 8),
              Align(alignment: Alignment.centerLeft, child: _action(g)),
            ],
            if (version != null &&
                version.changes.any((c) => c.commit != null)) ...[
              const SizedBox(height: 8),
              Align(
                alignment: Alignment.centerLeft,
                child: OutlinedButton(
                  onPressed: _sharing ? null : _sharePatch,
                  child: const Text(sharePatchLabel),
                ),
              ),
            ],
            if (_shareError case final error?) ErrorLine(error),
            if (_error case final error?) ErrorLine(error),
            if (_detailError case final error?) ErrorLine(error),
            if (version == null && _detailError == null)
              const Center(child: CircularProgressIndicator()),
            if (version != null) ...[
              const SizedBox(height: 16),
              Text('Changes', style: theme.textTheme.titleSmall),
              // Not a lazy list: the first changed one is scrolled to.
              for (final (i, change) in version.changes.indexed)
                KeyedSubtree(
                  key: i == firstChanged ? _firstChanged : null,
                  child: _changeTile(change),
                ),
              ExpansionTile(
                title: Text(
                  'All changes compared with PiDroid ${version.release}',
                ),
                subtitle: Text(
                  noFiles
                      ? unreadableLabel
                      : _counted(version.files.length, 'file'),
                ),
                children: [
                  for (final file in version.files)
                    _fileTile(file, now: (file, null)),
                ],
              ),
            ],
          ],
        ),
      ),
    );
  }

  String _state(UiJsGeneration g) => [
    'Installed ${DateFormat.yMMMd().add_jm().format(DateTime.fromMillisecondsSinceEpoch(g.createdMs))}',
    if (g.active) 'Running now',
    if (g.waiting) waitingCheckLine,
    if (_trying)
      tryingLine
    else if (g.replaced case final line?)
      line
    else if (g.parked case final why?)
      'Set aside: $why\n$setAsideLine'
    else if (!g.active && !g.waiting)
      'Not running',
  ].join('\n');

  Widget _action(UiJsGeneration g) {
    if (g.active || g.replaced != null) return const SizedBox.shrink();
    if (g.parked case final why?) {
      return FilledButton(
        onPressed: _busy ? null : () => _offerRetry(why),
        child: const Text(tryAgainLabel),
      );
    }
    return FilledButton(
      onPressed: _busy
          ? null
          : () => _switch(() => widget.gateway.setJsGeneration(g.id)),
      child: const Text(useVersionLabel),
    );
  }

  Widget _changeTile(UiJsChange c) {
    final added = c.files.fold(0, (n, f) => n + f.added);
    final removed = c.files.fold(0, (n, f) => n + f.removed);
    final moved = switch (c.moved) {
      'same' => sameLinesLabel,
      'changed' => changedLabel,
      'dropped' => alreadyPartLabel,
      'unreadable' => unreadableLabel,
      _ => null,
    };
    final approved = {for (final f in c.approvedFiles) f.path: f};
    final now = {for (final f in c.files) f.path: f};
    final differing = c.differingFiles.toSet();
    // The title is the message's first line.
    final body = c.message.split('\n').skip(1).join('\n').trim();
    // A dropped change has only what was approved.
    final commit = c.commit ?? c.approved;
    return ExpansionTile(
      initiallyExpanded: widget.showChanged && _toCheck(c),
      title: Text(c.subject),
      subtitle: Text(
        [
          // No time: the commit itself could not be read.
          if (c.timeMs != 0)
            "Assistant's words · "
                '${DateFormat.yMMMd().format(DateTime.fromMillisecondsSinceEpoch(c.timeMs))}',
          '${_counted(c.files.length, 'file')} · +$added −$removed',
          ?moved,
        ].join('\n'),
      ),
      expandedCrossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (body.isNotEmpty)
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 16),
            child: SelectableText(body),
          ),
        for (final path in {...now.keys, ...approved.keys}.toList()..sort())
          _fileTile(
            now[path] ?? approved[path]!,
            now: now[path] == null ? null : (now[path]!, commit),
            approved: differing.contains(path)
                ? (approved[path], c.approved)
                : null,
          ),
      ],
    );
  }

  /// A change to look at after an update.
  static bool _toCheck(UiJsChange c) =>
      c.moved == 'changed' || c.moved == 'unreadable';

  /// A file's row. [now] is the diff a tap opens and, for a file that differs from what the user
  /// approved, [approved] that one (no file there: that commit does not touch it).
  Widget _fileTile(
    UiJsFile file, {
    required (UiJsFile, String?)? now,
    (UiJsFile?, String)? approved,
  }) => ListTile(
    dense: true,
    title: Text(file.shown),
    subtitle: Text(
      [
        if (file.binary)
          'Binary file'
        // A change of kind alone has no lines to count.
        else if (file.added + file.removed > 0 ||
            !_kindLabels.containsKey(file.change))
          '+${file.added} −${file.removed}',
        ?_kindLabels[file.change],
        if (file.change == 'added') 'new file',
        if (file.change == 'deleted') 'deleted',
        if (!file.run) notRunLabel,
        if (approved != null) differsLabel,
      ].join(' · '),
    ),
    onTap: () => Navigator.of(context).push(
      MaterialPageRoute<void>(
        builder: (_) => FileDiffPage(
          gateway: widget.gateway,
          id: widget.id,
          file: file,
          now: now == null ? null : (commit: now.$2),
          approved: approved == null || approved.$1 == null
              ? null
              : (commit: approved.$2),
          switchable: approved != null,
        ),
      ),
    ),
  );
}

/// One file's diff. A file that differs from what the user approved has a switch between that and
/// what the version holds now.
class FileDiffPage extends StatefulWidget {
  const FileDiffPage({
    super.key,
    required this.gateway,
    required this.id,
    required this.file,
    required this.now,
    required this.approved,
    required this.switchable,
  });

  final Gateway gateway;
  final int id;
  final UiJsFile file;

  /// The commit of each side ([now]'s `null` commit: the whole version); a `null` side does not
  /// touch the file.
  final ({String? commit})? now;
  final ({String? commit})? approved;
  final bool switchable;

  @override
  State<FileDiffPage> createState() => _FileDiffPageState();
}

class _FileDiffPageState extends State<FileDiffPage> {
  late bool _showApproved = widget.now == null;
  Future<UiJsFileDiff>? _diff;

  @override
  void initState() {
    super.initState();
    _read();
  }

  static bool _fileHeader(UiDiffLine l) =>
      l.kind == 'header' &&
      (l.text.startsWith('--- ') || l.text.startsWith('+++ '));

  void _read() {
    final side = _showApproved ? widget.approved : widget.now;
    _diff = side == null
        ? null
        : widget.gateway.jsFileDiff(widget.id, side.commit, widget.file.path);
  }

  @override
  Widget build(BuildContext context) => SectionScaffold(
    // The name alone: a long path would be cut before it. The whole path is below.
    title: widget.file.shown.split('/').last,
    body: SingleChildScrollView(
      padding: const EdgeInsets.all(16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          SelectableText(widget.file.shown),
          if (widget.switchable)
            SegmentedButton<bool>(
              segments: const [
                ButtonSegment(value: true, label: Text(asApprovedLabel)),
                ButtonSegment(value: false, label: Text(nowLabel)),
              ],
              selected: {_showApproved},
              onSelectionChanged: (s) => setState(() {
                _showApproved = s.single;
                _read();
              }),
            ),
          const SizedBox(height: 8),
          if (_diff == null)
            Text(_showApproved ? notApprovedLine : notNowLine)
          else
            FutureBuilder(
              // A new side is a new read: nothing of the other one stays.
              key: ValueKey(_showApproved),
              future: _diff,
              builder: (context, read) {
                if (read.error case final UiError e) {
                  return ErrorLine(e.message);
                }
                final diff = read.data;
                if (diff == null) {
                  return const Center(child: CircularProgressIndicator());
                }
                return Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    if (diff.leftOut > 0)
                      Text(
                        '${_counted(diff.leftOut, 'line')} of this diff not '
                        'shown whole.',
                      ),
                    if (diff.lines.isEmpty)
                      const Text('No lines differ.')
                    else
                      SelectionArea(
                        child: DiffText([
                          // The page names the file: the header's two file
                          // lines would say it again.
                          for (final l in diff.lines)
                            if (!_fileHeader(l)) (l.kind, l.text),
                        ]),
                      ),
                  ],
                );
              },
            ),
        ],
      ),
    ),
  );
}
