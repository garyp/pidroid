import 'package:material_ui/material_ui.dart';

import '../agent_frame.dart';
import '../gateway/gateway.dart';
import '../src/rust/ui/api.dart';
import 'settings_page.dart';
import 'skill_review_page.dart';

/// The fields of a pasted `https://github.com/<owner>/<repo>/tree/<ref>/<folder>` address,
/// or `null` for any other. The first segment after `tree` is read as the ref, so a branch
/// with a `/` in its name has to be typed.
({String url, String ref, String folder})? githubTreeLink(String text) {
  final uri = Uri.tryParse(text.trim());
  if (uri == null || uri.scheme != 'https' || uri.host != 'github.com') {
    return null;
  }
  final s = uri.pathSegments.where((p) => p.isNotEmpty).toList();
  if (s.length < 4 || s[2] != 'tree') return null;
  return (
    url: 'https://github.com/${s[0]}/${s[1]}',
    ref: s[3],
    folder: s.sublist(4).join('/'),
  );
}

/// The error a fetch shows. The fetch runs in the agent's runtime, which does not start
/// before a model provider is set up.
String fetchErrorText(Object e) => switch (e) {
  UiError(code: 'not_running', :final message)
      when message.contains('missing_key') =>
    'Fetching needs a model provider. Add one in Settings → Providers.',
  _ => errorText(e),
};

/// Settings → Skills → Add from git: the repository's address, ref and folder. **Fetch**
/// ([Gateway.addSkillFromGit]) stages a review and opens [SkillReviewPage]; when the folder
/// holds no skill, the folders that do are listed to pick from. Nothing is written before the
/// review's Turn on. Pops `true` once the skill is on.
class AddSkillPage extends StatefulWidget {
  const AddSkillPage({super.key, required this.gateway});

  final Gateway gateway;

  @override
  State<AddSkillPage> createState() => _AddSkillPageState();
}

class _AddSkillPageState extends State<AddSkillPage> {
  final _url = TextEditingController();
  final _ref = TextEditingController();
  final _folder = TextEditingController();
  List<String> _folders = const [];
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _url.dispose();
    _ref.dispose();
    _folder.dispose();
    super.dispose();
  }

  Future<void> _fetch() async {
    if (_busy) return;
    if (githubTreeLink(_url.text) case final link?) {
      _url.text = link.url;
      _ref.text = link.ref;
      _folder.text = link.folder;
    }
    setState(() {
      _busy = true;
      _error = null;
      _folders = const [];
    });
    try {
      final found = await widget.gateway.addSkillFromGit(
        _url.text,
        _ref.text,
        _folder.text,
      );
      if (!mounted) return;
      if (found.review case final review?) {
        final on = await Navigator.of(context).push<bool>(
          MaterialPageRoute(
            builder: (_) => SkillReviewPage(
              gateway: widget.gateway,
              review: review,
              imported: true,
            ),
          ),
        );
        if (on == true && mounted) Navigator.of(context).pop(true);
      } else {
        setState(() => _folders = found.folders);
      }
    } catch (e) {
      if (mounted) setState(() => _error = fetchErrorText(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Widget _field(
    String key,
    TextEditingController c,
    String label, [
    String? hint,
  ]) => Padding(
    padding: const EdgeInsets.only(bottom: 12),
    child: TextField(
      key: ValueKey(key),
      controller: c,
      enabled: !_busy,
      autocorrect: false,
      enableSuggestions: false,
      keyboardType: TextInputType.url,
      decoration: InputDecoration(
        labelText: label,
        hintText: hint,
        border: const OutlineInputBorder(),
      ),
      onSubmitted: (_) => _fetch(),
    ),
  );

  @override
  Widget build(BuildContext context) => SectionScaffold(
    title: 'Add from git',
    body: ListView(
      padding: const EdgeInsets.all(16),
      children: [
        _field('git-url', _url, 'Repository address', 'https://…'),
        _field('git-ref', _ref, 'Branch, tag or commit (optional)'),
        _field('git-folder', _folder, 'Folder (optional)'),
        Text(
          'A private repository works only on github.com, with a GitHub token '
          'saved in Settings → Secrets.',
          style: Theme.of(context).textTheme.bodySmall,
        ),
        const SizedBox(height: 12),
        if (_error case final e?) ErrorLine(e),
        Align(
          alignment: Alignment.centerRight,
          child: FilledButton(
            onPressed: _busy ? null : _fetch,
            child: const Text('Fetch'),
          ),
        ),
        if (_busy) const LinearProgressIndicator(),
        if (_folders.isNotEmpty) ...[
          const SizedBox(height: 16),
          const Text('There is no skill there. These folders have one:'),
          AgentContentFrame(
            capped: false,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                for (final f in _folders)
                  ListTile(
                    dense: true,
                    contentPadding: EdgeInsets.zero,
                    title: Text(f.isEmpty ? '(top of the repository)' : f),
                    onTap: _busy
                        ? null
                        : () {
                            _folder.text = f;
                            _fetch();
                          },
                  ),
              ],
            ),
          ),
        ],
      ],
    ),
  );
}
