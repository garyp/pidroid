import 'package:intl/intl.dart';

/// [t] relative to [now], short: `now`, `5 min`, `3 h`, then the weekday within a week, the
/// day and month within the year, else the date, in `intl`'s formats for [locale] (its default
/// when `null`).
String relativeTime(DateTime t, DateTime now, [String? locale]) {
  final d = now.difference(t);
  if (d.inMinutes < 1) return 'now';
  if (d.inHours < 1) return '${d.inMinutes} min';
  if (d.inDays < 1) return '${d.inHours} h';
  if (d.inDays < 7) return DateFormat.E(locale).format(t);
  if (t.year == now.year) return DateFormat.MMMd(locale).format(t);
  return DateFormat.yMMMd(locale).format(t);
}
