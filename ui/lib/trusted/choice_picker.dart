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
/// reported. [enabled] false (an unarmed card) shows the ticks but takes no tap. At most
/// [maxPick] items are ticked (the schema's `maxItems`, which Rust enforces on the answer):
/// at the limit the unticked rows take no tap, and when the list is longer than the limit a
/// line says how many can be chosen.
class ChoicePicker extends StatefulWidget {
  const ChoicePicker({
    super.key,
    required this.title,
    required this.choices,
    required this.covered,
    required this.onChanged,
    required this.maxPick,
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
  final int maxPick;
  final bool enabled;

  /// Rust's preselected items in its order, at most [maxPick] of them.
  static Set<String> defaultTicks(List<UiChoice> choices, int maxPick) => {
    for (final c in choices.where((c) => c.ticked).take(maxPick)) c.id,
  };

  /// The line saying how many items one answer may pick.
  static String limitLine(int maxPick) => maxPick == 1
      ? 'You can choose 1 item.'
      : 'You can choose up to $maxPick items.';

  @override
  State<ChoicePicker> createState() => _ChoicePickerState();
}

class _ChoicePickerState extends State<ChoicePicker> {
  late final Set<String> _ticked = ChoicePicker.defaultTicks(
    widget.choices,
    widget.maxPick,
  );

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
          if (widget.choices.length > widget.maxPick)
            Text(
              ChoicePicker.limitLine(widget.maxPick),
              key: const ValueKey('pick-limit'),
              style: label,
            ),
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
              onChanged:
                  widget.enabled &&
                      (_ticked.contains(c.id) ||
                          _ticked.length < widget.maxPick)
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
