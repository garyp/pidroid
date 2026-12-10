// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../src/rust/ui/api/types.dart';

/// A picker card's items (design "The generic picker"): Rust's heading, the items a grant
/// already covers (ticked, disabled, with Rust's scope text: B34, the picker only adds), the
/// items to choose from (Rust's preselected ones ticked first), and the footer. The option
/// titles are device data: plain list text, never part of Rust's sentence and never a button.
///
/// It reports the ticked ids of [choices] through [onChanged]; covered items are never
/// reported. [enabled] false (an unarmed card) shows the ticks but takes no tap.
class ChoicePicker extends StatefulWidget {
  const ChoicePicker({
    super.key,
    required this.title,
    required this.choices,
    required this.covered,
    required this.onChanged,
    this.enabled = true,
  });

  /// The design's footer, word for word (design "Card copy"): the one place the card names
  /// removing access, and it points to Settings.
  static const footer =
      'What it reads is sent to your model provider. To remove access you already gave, use '
      'Settings → Permissions.';

  final String title;
  final List<UiChoice> choices;
  final List<UiCovered> covered;
  final ValueChanged<Set<String>> onChanged;
  final bool enabled;

  @override
  State<ChoicePicker> createState() => _ChoicePickerState();
}

class _ChoicePickerState extends State<ChoicePicker> {
  late final Set<String> _ticked = {
    for (final c in widget.choices)
      if (c.ticked) c.id,
  };

  void _toggle(String id, bool on) {
    setState(() => on ? _ticked.add(id) : _ticked.remove(id));
    widget.onChanged({..._ticked});
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final label = theme.textTheme.labelMedium?.copyWith(
      color: theme.colorScheme.onSurfaceVariant,
    );
    // The trusted frame paints its own background: the rows' ink needs a Material of theirs.
    return Material(
      type: MaterialType.transparency,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(widget.title, style: theme.textTheme.titleSmall),
          for (final c in widget.covered)
            CheckboxListTile(
              key: ValueKey('covered-${c.id}'),
              value: true,
              onChanged: null,
              dense: true,
              contentPadding: EdgeInsets.zero,
              controlAffinity: ListTileControlAffinity.leading,
              title: Text(c.title),
              subtitle: Text(c.scope),
            ),
          for (final c in widget.choices)
            CheckboxListTile(
              key: ValueKey('choice-${c.id}'),
              value: _ticked.contains(c.id),
              onChanged: widget.enabled
                  ? (on) => _toggle(c.id, on ?? false)
                  : null,
              dense: true,
              contentPadding: EdgeInsets.zero,
              controlAffinity: ListTileControlAffinity.leading,
              title: Text(c.title),
            ),
          const SizedBox(height: 4),
          Text(ChoicePicker.footer, style: label),
        ],
      ),
    );
  }
}
