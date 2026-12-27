import 'package:material_ui/material_ui.dart';

import '../agent_frame.dart';
import '../src/rust/ui/api/types.dart';

/// Settings → Secrets' field for one secret an extension declares: write-only (the value is hidden as it is typed,
/// cleared once saved and never read back). The label and hint are the extension's words, framed unless a built-in
/// declares them; the "Used by" and destination lines are PiDroid's.
class DeclaredSecretCard extends StatefulWidget {
  const DeclaredSecretCard({
    super.key,
    required this.secret,
    required this.onSave,
    required this.onRemove,
  });

  final UiDeclaredSecret secret;

  /// Saves the typed value; false when the core refused it, and the field then keeps it.
  final Future<bool> Function(String value) onSave;

  /// Removes the saved value; null while the page cannot remove one. Offered only when a value is saved.
  final VoidCallback? onRemove;

  @override
  State<DeclaredSecretCard> createState() => _DeclaredSecretCardState();
}

class _DeclaredSecretCardState extends State<DeclaredSecretCard> {
  final _value = TextEditingController();
  bool _saving = false;

  @override
  void initState() {
    super.initState();
    _value.addListener(() => setState(() {}));
  }

  @override
  void dispose() {
    _value.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    final value = _value.text.trim();
    if (_saving || value.isEmpty) return;
    setState(() => _saving = true);
    final saved = await widget.onSave(value);
    if (!mounted) return;
    // The value goes at once: nothing on this page keeps it.
    if (saved) _value.clear();
    setState(() => _saving = false);
  }

  /// `a`, `a and b`, `a, b and c`.
  static String _names(List<String> names) => names.length < 2
      ? names.join()
      : '${names.sublist(0, names.length - 1).join(', ')} and ${names.last}';

  @override
  Widget build(BuildContext context) {
    final secret = widget.secret;
    final title = Theme.of(context).textTheme.titleSmall;
    final own = Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text(secret.label, style: title),
        if (secret.hint case final hint?) ...[
          const SizedBox(height: 4),
          Text(hint),
        ],
      ],
    );
    final extensions = secret.usedBy.length == 1 ? 'extension' : 'extensions';
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (secret.builtin) own else AgentContentFrame(child: own),
            const SizedBox(height: 4),
            Text('Used by the ${_names(secret.usedBy)} $extensions'),
            Text('Sent only to ${secret.hosts}'),
            if (secret.savedNote case final note?)
              Text(
                note,
                style: TextStyle(color: Theme.of(context).colorScheme.error),
              )
            else if (secret.saved)
              const Text('A value is saved. Saving another replaces it.'),
            const SizedBox(height: 8),
            TextField(
              controller: _value,
              obscureText: true,
              autocorrect: false,
              enableSuggestions: false,
              enableInteractiveSelection: false,
              decoration: const InputDecoration(
                labelText: 'Value',
                border: OutlineInputBorder(),
              ),
              onSubmitted: (_) => _save(),
            ),
            Row(
              mainAxisAlignment: MainAxisAlignment.end,
              children: [
                if (secret.saved)
                  TextButton(
                    onPressed: _saving ? null : widget.onRemove,
                    child: const Text('Remove'),
                  ),
                TextButton(
                  onPressed: _saving || _value.text.trim().isEmpty
                      ? null
                      : _save,
                  child: const Text('Save'),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}
