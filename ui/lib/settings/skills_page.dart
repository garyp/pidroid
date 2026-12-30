import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../agent_frame.dart';
import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api/types.dart';
import 'add_skill_page.dart';
import 'package_review_page.dart';
import 'settings_page.dart';
import 'skill_review_page.dart';

/// Settings → Skills (plan 2d Task 5; owner answers 1, 2 and 6): every skill the `skills`
/// built-in found ([Gateway.watchSkills]) with its source line and state chip (Rust's text),
/// the scripts note and its diagnostics, then the skills found but not listed
/// ([Gateway.watchSkillProblems]). **Review** (needs review or changed) opens
/// [SkillReviewPage]; **Import** (the document picker) opens [SkillReviewPage] for a skill
/// archive (`.zip`, `.skill`) or [PackageReviewPage] for a Pi package (`.tgz`, `.zip`; plan 2f
/// Task 8), as Rust's [UiImport] says; **Turn on**/**Turn
/// off** and **Delete** (after a confirm) act on a skill of yours. An extension's skill has
/// Review and Turn on/off but no Delete: it leaves with its extension (plan 2d Task 7). A
/// built-in skill has no actions. **Add from git** opens [AddSkillPage]; a skill that came
/// from a git URL shows it, with **Check for update** (a branch) or **Change version** (a tag
/// or commit). Nothing checks by itself.
///
/// Names, descriptions, diagnostics and problems come from skill files, so they sit in
/// [AgentContentFrame]s as plain text. One action runs at a time.
class SkillsPage extends StatefulWidget {
  const SkillsPage({super.key, required this.gateway, required this.host});

  final Gateway gateway;
  final Host host;

  @override
  State<SkillsPage> createState() => _SkillsPageState();
}

class _SkillsPageState extends State<SkillsPage> {
  List<UiSkill>? _skills;
  List<String> _problems = const [];
  String? _error;
  bool _busy = false;
  final _subs = <StreamSubscription<Object?>>[];

  @override
  void initState() {
    super.initState();
    _subs
      ..add(
        widget.gateway.watchSkills().listen(
          (l) => setState(() => _skills = l),
          onError: (Object e) => setState(() => _error = errorText(e)),
        ),
      )
      ..add(
        widget.gateway.watchSkillProblems().listen(
          (l) => setState(() => _problems = l),
        ),
      );
    widget.gateway.skills().then(
      (l) {
        // A watch event may have come first; either is Rust's current list.
        if (mounted && _skills == null) setState(() => _skills = l);
      },
      onError: (Object e) {
        if (mounted) setState(() => _error = errorText(e));
      },
    );
  }

  @override
  void dispose() {
    for (final s in _subs) {
      s.cancel();
    }
    super.dispose();
  }

  /// Runs [action] unless one runs; a refusal shows Rust's text.
  Future<void> _run(Future<void> Function() action) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await action();
    } catch (e) {
      if (mounted) setState(() => _error = errorText(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _openReview(UiSkillReview review, {bool imported = false}) =>
      Navigator.of(context).push<bool>(
        MaterialPageRoute(
          builder: (_) => SkillReviewPage(
            gateway: widget.gateway,
            host: widget.host,
            review: review,
            imported: imported,
          ),
        ),
      );

  Future<void> _review(UiSkill s) => _run(() async {
    final review = await widget.gateway.reviewSkill(s.key);
    if (mounted) await _openReview(review);
  });

  Future<void> _import() => _run(() async {
    final StagedFile? picked;
    try {
      picked = await widget.host.pickDocument();
    } on HostError catch (e) {
      if (e.cancelled) return;
      rethrow;
    }
    if (picked == null) return;
    if (picked.error case final error?) {
      if (mounted) setState(() => _error = error);
      return;
    }
    final import = await widget.gateway.importSkill(picked.path);
    if (!mounted) return;
    if (import.skill case final review?) {
      await _openReview(review, imported: true);
    } else if (import.package case final review?) {
      await Navigator.of(context).push<bool>(
        MaterialPageRoute(
          builder: (_) => PackageReviewPage(
            gateway: widget.gateway,
            host: widget.host,
            review: review,
          ),
        ),
      );
    }
  });

  Future<void> _addFromGit() => Navigator.of(context).push<bool>(
    MaterialPageRoute(
      builder: (_) => AddSkillPage(gateway: widget.gateway, host: widget.host),
    ),
  );

  /// Says what came of a row's action where it can be seen however far the list is scrolled.
  void _say(String text) => ScaffoldMessenger.of(context)
    ..hideCurrentSnackBar()
    ..showSnackBar(SnackBar(content: Text(text)));

  /// Fetches [s]'s source again, at [ref] when given, and opens the review of what changed.
  Future<void> _update(UiSkill s, [String? ref]) => _run(() async {
    final UiSkillFetch found;
    try {
      found = await widget.gateway.updateSkillFromGit(s.key, ref);
    } catch (e) {
      if (mounted) _say(errorText(e));
      return;
    }
    if (!mounted) return;
    if (found.review case final review?) {
      await _openReview(review, imported: true);
    } else if (found.upToDate) {
      _say('Up to date: ${s.name}');
    } else {
      _say('There is no skill at that folder in the repository now.');
    }
  });

  Future<void> _changeVersion(UiSkill s) async {
    final ref = await showDialog<String>(
      context: context,
      builder: (_) => _RefDialog(initial: s.origin!.reference),
    );
    if (ref != null) await _update(s, ref);
  }

  Future<void> _delete(UiSkill s) async {
    // `user/<dir>`: Rust checked `<dir>` (letters, digits, `.`, `_`, `-`).
    final dir = s.key.substring(s.key.indexOf('/') + 1);
    final yes = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Delete this skill?'),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            AgentContentFrame(capped: false, child: Text(s.name)),
            const SizedBox(height: 8),
            Text('Its folder /files/skills/$dir and its review are removed.'),
          ],
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(context).pop(true),
            child: const Text('Delete'),
          ),
        ],
      ),
    );
    if (yes == true) await _run(() => widget.gateway.deleteSkill(s.key));
  }

  Widget _row(UiSkill s) {
    final theme = Theme.of(context);
    final mine = s.source == 'user';
    // An extension's skill is reviewed and turned on or off like one of yours; it leaves
    // with its extension, so it has no Delete (plan 2d Task 7).
    final editable = mine || s.source == 'extension';
    final scripts = s.scripts.toInt();
    final buttons = <Widget>[
      if (editable && (s.state == 'needs_review' || s.state == 'changed'))
        TextButton(
          onPressed: _busy ? null : () => _review(s),
          child: const Text('Review'),
        ),
      if (editable && s.state == 'off')
        TextButton(
          onPressed: _busy
              ? null
              : () => _run(() => widget.gateway.setSkillOn(s.key, true)),
          child: const Text('Turn on'),
        ),
      if (editable && (s.state == 'on' || s.state == 'name_taken'))
        TextButton(
          onPressed: _busy
              ? null
              : () => _run(() => widget.gateway.setSkillOn(s.key, false)),
          child: const Text('Turn off'),
        ),
      if (s.origin case final o?)
        TextButton(
          onPressed: _busy
              ? null
              : () => o.kind == 'branch' ? _update(s) : _changeVersion(s),
          child: Text(
            o.kind == 'branch' ? 'Check for update' : 'Change version',
          ),
        ),
      if (mine)
        TextButton(
          onPressed: _busy ? null : () => _delete(s),
          child: const Text('Delete'),
        ),
    ];
    return Card(
      key: ValueKey('skill:${s.key}'),
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            AgentContentFrame(
              capped: false,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Text(s.name, style: theme.textTheme.titleSmall),
                  Text(s.description),
                  for (final d in s.diagnostics)
                    Text(d, style: TextStyle(color: theme.colorScheme.error)),
                ],
              ),
            ),
            const SizedBox(height: 8),
            Wrap(
              spacing: 8,
              runSpacing: 4,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                Chip(label: Text(s.stateText)),
                Text(s.sourceText),
              ],
            ),
            if (scripts > 0) Text('Has scripts PiDroid cannot run ($scripts)'),
            if (s.origin case final o?) SkillOriginView(o),
            if (buttons.isNotEmpty)
              Wrap(alignment: WrapAlignment.end, children: buttons),
          ],
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final skills = _skills;
    return SectionScaffold(
      title: 'Skills',
      body: ListView(
        padding: const EdgeInsets.all(16),
        children: [
          // The caption names what Import takes; on a phone it does not fit the app bar.
          Row(
            children: [
              Expanded(
                child: Text(
                  'A skill (.zip, .skill) or a Pi package (.tgz, .zip)',
                  style: Theme.of(context).textTheme.bodySmall,
                ),
              ),
              const SizedBox(width: 8),
              TextButton(
                onPressed: _busy ? null : _import,
                child: const Text('Import'),
              ),
            ],
          ),
          Align(
            alignment: Alignment.centerRight,
            child: TextButton(
              onPressed: _busy ? null : _addFromGit,
              child: const Text('Add from git'),
            ),
          ),
          const SizedBox(height: 8),
          if (_error case final error?) ErrorLine(error),
          if (_busy) const LinearProgressIndicator(),
          if (skills != null && skills.isEmpty) const Text('No skills yet.'),
          for (final s in skills ?? const <UiSkill>[]) _row(s),
          if (_problems.isNotEmpty) ...[
            const SizedBox(height: 16),
            Text('Not listed', style: Theme.of(context).textTheme.titleSmall),
            const SizedBox(height: 4),
            AgentContentFrame(
              capped: false,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [for (final p in _problems) Text(p)],
              ),
            ),
          ],
        ],
      ),
    );
  }
}

/// Change version: the branch, tag or commit id to fetch instead. Pops the text.
class _RefDialog extends StatefulWidget {
  const _RefDialog({required this.initial});

  final String initial;

  @override
  State<_RefDialog> createState() => _RefDialogState();
}

class _RefDialogState extends State<_RefDialog> {
  late final _ref = TextEditingController(text: widget.initial);

  @override
  void dispose() {
    _ref.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: const Text('Change version'),
    content: TextField(
      controller: _ref,
      autofocus: true,
      autocorrect: false,
      enableSuggestions: false,
      decoration: const InputDecoration(labelText: 'Branch, tag or commit'),
    ),
    actions: [
      TextButton(
        onPressed: () => Navigator.of(context).pop(),
        child: const Text('Cancel'),
      ),
      FilledButton(
        onPressed: () => Navigator.of(context).pop(_ref.text),
        child: const Text('Fetch'),
      ),
    ],
  );
}
