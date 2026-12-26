import 'dart:async';

import 'package:clock/clock.dart';
import 'package:intl/intl.dart';
import 'package:material_ui/material_ui.dart';

import 'relative_time.dart';

/// When an Inbox entry arrived or a conversation message was sent ([atMs], Unix
/// milliseconds): its age ([relativeTime]), kept
/// current while it shows, and on a tap the exact date and time. Both follow the phone's locale
/// and time zone; the time is 24 hour when the phone is set so, else as the locale writes it.
class ArrivalTime extends StatefulWidget {
  const ArrivalTime(
    this.atMs, {
    super.key,
    this.alignment = AlignmentDirectional.centerEnd,
  });

  final int atMs;

  /// Where the age sits across its row.
  final AlignmentGeometry alignment;

  @override
  State<ArrivalTime> createState() => _ArrivalTimeState();
}

class _ArrivalTimeState extends State<ArrivalTime> {
  late final Timer _tick;

  @override
  void initState() {
    super.initState();
    _tick = Timer.periodic(const Duration(seconds: 30), (_) => setState(() {}));
  }

  @override
  void dispose() {
    _tick.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final at = DateTime.fromMillisecondsSinceEpoch(widget.atMs);
    final locale = _dateLocale(View.of(context).platformDispatcher.locale);
    final date = DateFormat.yMMMMEEEEd(locale);
    final exact = MediaQuery.alwaysUse24HourFormatOf(context)
        ? date.add_Hm()
        : date.add_jm();
    final theme = Theme.of(context);
    return Align(
      alignment: widget.alignment,
      child: Tooltip(
        message: exact.format(at),
        triggerMode: TooltipTriggerMode.tap,
        // Under the age, clear of what is above it (on an Inbox card, the buttons above).
        preferBelow: true,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 4),
          child: Text(
            relativeTime(at, clock.now(), locale),
            style: theme.textTheme.labelSmall?.copyWith(
              color: theme.colorScheme.onSurfaceVariant,
            ),
          ),
        ),
      ),
    );
  }
}

/// The `intl` locale for the phone's [locale], keeping its region or script where `intl` has it
/// (the app's resolved locale has the language only).
String _dateLocale(Locale locale) {
  final script = locale.scriptCode;
  if (script != null) {
    final withScript = '${locale.languageCode}_$script';
    if (DateFormat.localeExists(withScript)) return withScript;
  }
  return Intl.verifiedLocale(
    locale.toString(),
    DateFormat.localeExists,
    onFailure: (_) => 'en_US',
  )!;
}
