import 'package:material_ui/material_ui.dart';

/// The height of a collapsed tool call or thinking line. The conversation keeps these lines
/// slim, so it is under Material's 48 dp target; the whole width of the line takes the tap.
const compactRowHeight = 36.0;

/// The expand button at the end of a compact line.
class CompactExpandButton extends StatelessWidget {
  const CompactExpandButton({
    super.key,
    required this.expanded,
    required this.tooltip,
    required this.onPressed,
  });

  final bool expanded;
  final String tooltip;
  final VoidCallback onPressed;

  @override
  Widget build(BuildContext context) => IconButton(
    tooltip: tooltip,
    iconSize: 18,
    padding: EdgeInsets.zero,
    style: IconButton.styleFrom(
      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
      minimumSize: const Size.square(compactRowHeight),
      fixedSize: const Size.square(compactRowHeight),
      foregroundColor: Theme.of(context).colorScheme.onSurfaceVariant,
    ),
    icon: Icon(expanded ? Icons.expand_less : Icons.expand_more),
    onPressed: onPressed,
  );
}
