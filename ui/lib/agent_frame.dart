// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

/// The box around everything an agent draws (an A2UI surface): clipped, inset 8 dp, with an
/// `outlineVariant` border. Agent content cannot paint outside it, so it can never draw
/// over a trusted frame's edge or badge.
class AgentContentFrame extends StatelessWidget {
  const AgentContentFrame({super.key, required this.child});

  final Widget child;

  @override
  Widget build(BuildContext context) {
    const radius = BorderRadius.all(Radius.circular(12));
    return DecoratedBox(
      decoration: BoxDecoration(
        border: Border.all(color: Theme.of(context).colorScheme.outlineVariant),
        borderRadius: radius,
      ),
      child: ClipRRect(
        borderRadius: radius,
        child: Padding(padding: const EdgeInsets.all(8), child: child),
      ),
    );
  }
}
