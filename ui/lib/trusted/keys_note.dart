// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

/// Rust's line naming the saved keys an approval also lets requests use (spec C22), with a
/// key icon: on the approval card and on a notice that grants `net:` access. The text is
/// Rust's, never worded here.
class KeysNote extends StatelessWidget {
  const KeysNote(this.note, {super.key});

  final String note;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Row(
      key: const ValueKey('keys-note'),
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Icon(
          Icons.key_outlined,
          size: 18,
          color: theme.colorScheme.onSurfaceVariant,
        ),
        const SizedBox(width: 8),
        Expanded(
          // Isolated left to right, like every Rust value.
          child: Directionality(
            textDirection: TextDirection.ltr,
            child: Text(note, style: theme.textTheme.bodyMedium),
          ),
        ),
      ],
    );
  }
}
