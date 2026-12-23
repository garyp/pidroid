import 'package:material_ui/material_ui.dart';

/// The frame around trusted UI (approval cards and the Inbox's grant actions, spec §7.3): a
/// 2 dp border in the theme's `tertiary` color, a lock badge over the border's top-left edge,
/// and the title "PiDroid asks". The color proves nothing (S6); trust comes from where the
/// frame is: never inside an [AgentContentFrame](../agent_frame.dart), whose clip keeps every
/// agent surface from drawing over this edge. Only Rust-written text goes inside, apart from
/// text shown as the agent's: under its own label and set off from Rust's words.
class TrustedFrame extends StatelessWidget {
  const TrustedFrame({super.key, required this.child});

  final Widget child;

  /// The badge's size; the border runs through its middle.
  static const double _badge = 24;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    return Stack(
      children: [
        Container(
          margin: const EdgeInsets.only(top: _badge / 2),
          padding: const EdgeInsets.fromLTRB(16, _badge / 2 + 8, 16, 16),
          decoration: BoxDecoration(
            color: scheme.surface,
            border: Border.all(color: scheme.tertiary, width: 2),
            borderRadius: const BorderRadius.all(Radius.circular(12)),
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Text('PiDroid asks', style: theme.textTheme.titleMedium),
              const SizedBox(height: 8),
              child,
            ],
          ),
        ),
        PositionedDirectional(
          start: 12,
          top: 0,
          child: Container(
            width: _badge,
            height: _badge,
            decoration: BoxDecoration(
              color: scheme.tertiary,
              shape: BoxShape.circle,
            ),
            child: Icon(
              Icons.lock,
              size: 14,
              color: scheme.onTertiary,
              semanticLabel: 'PiDroid',
            ),
          ),
        ),
      ],
    );
  }
}
