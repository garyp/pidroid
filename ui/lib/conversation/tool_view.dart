import 'dart:convert';

import 'package:a2ui_core/a2ui_core.dart' show BasicCatalog;
import 'package:material_ui/material_ui.dart';

import '../home/surface_view.dart';
import '../src/rust/ui/api/types.dart';

/// The view for a tool row (Global Constraints "Tool views", lookup): a row stamped with an
/// `ext`/`ver` that has views (a built-in, or an installed extension's version: plan 2a
/// Task 9) takes that version's view for [tool], else the view a built-in declares for
/// [tool]. A stamp naming no known `ext`@`ver` gets no view: any tool can forge a stamp. An
/// unstamped row (no result yet) takes the view a built-in declares for [tool]. Only a
/// built-in's view ever stands in for another's tool: an installed extension's views draw
/// only rows stamped with its own version. Null means the 1c fallback row.
UiToolView? viewFor(
  List<UiToolView> views,
  String tool, {
  String? ext,
  String? ver,
}) {
  if (ext != null || ver != null) {
    if (!views.any((v) => v.ext == ext && v.ver == ver)) return null;
    for (final v in views) {
      if (v.ext == ext && v.ver == ver && v.tool == tool) return v;
    }
  }
  for (final v in views) {
    if (v.builtin && v.tool == tool) return v;
  }
  return null;
}

/// The icon of a view's `icon` value; an unknown value gets the `tool` icon.
IconData toolViewIcon(String icon) => switch (icon) {
  'file' => Icons.description_outlined,
  'search' => Icons.search,
  'web' => Icons.public,
  'share' => Icons.share_outlined,
  'open' => Icons.open_in_new,
  'bell' => Icons.notifications_outlined,
  'ui' => Icons.dashboard_outlined,
  'key' => Icons.vpn_key_outlined,
  'code' => Icons.code,
  'event' => Icons.event_outlined,
  _ => Icons.build_outlined,
};

/// Most characters a summary line has.
const maxSummary = 120;

/// [text] on one line (whitespace runs become one space), cut to [maxSummary] characters
/// with an ellipsis, never splitting a surrogate pair.
String oneLine(String text) {
  text = text.replaceAll(RegExp(r'\s+'), ' ').trim();
  if (text.length <= maxSummary) return text;
  var cut = text.substring(0, maxSummary - 1);
  final last = cut.codeUnitAt(cut.length - 1);
  if (last >= 0xD800 && last <= 0xDBFF) cut = cut.substring(0, cut.length - 1);
  return '$cut…';
}

/// The summary rule (Global Constraints): `{args.<key>}` and `{details.<key>}` take the
/// top-level string or number value of [args] / [details] (decoded JSON); a missing key or
/// any other value renders empty. Plain text on one line, cut to 120 characters.
String renderSummary(String pattern, Object? args, Object? details) {
  final text = pattern.replaceAllMapped(
    RegExp(r'\{(args|details)\.([^{}]*)\}'),
    (m) {
      final source = m[1] == 'args' ? args : details;
      final value = source is Map ? source[m[2]] : null;
      return value is String || value is num ? '$value' : '';
    },
  );
  return oneLine(text);
}

/// The `{details.<key>}` placeholders, each after whitespace, that end a pattern which also
/// takes arguments.
final _trailingDetails = RegExp(
  r'^(.*\{args\.[^{}]*\}.*?)((?:\s+\{details\.[^{}]*\})+)$',
);

/// [renderSummary] in two parts, for a line with no room for all of it. `tail` is what the
/// details at the end of [pattern] render, after its arguments: what the call reports, so
/// it shows whole and `head` is cut first. It is empty for any other pattern.
({String head, String tail}) summaryParts(
  String pattern,
  Object? args,
  Object? details,
) {
  final split = _trailingDetails.firstMatch(pattern);
  return (
    head: renderSummary(split?[1] ?? pattern, args, details),
    tail: renderSummary(split?[2] ?? '', args, details),
  );
}

/// JSON [text] decoded, or null when absent or not JSON.
Object? decodeOrNull(String? text) {
  if (text == null) return null;
  try {
    return jsonDecode(text);
  } on FormatException {
    return null;
  }
}

/// A view's `components` as a surface bound to `{args, details, output, status}` (Global
/// Constraints "Tool views"), rendered like any agent surface. It has no frame of its own:
/// the caller (`ToolRow`) puts it inside the row's `AgentContentFrame`. Its actions go to the
/// agent under the row's item key (`tool:<entry id>:<callId>`); its renderer errors are only
/// logged in debug builds (the view is PiDroid's or an installed extension's, not the model's
/// to fix). Spec §7.6 enables view actions only while the stamped extension is loaded: with
/// a null [surfaceKey] (`ToolRow` passes one for a version that is not active) they send
/// nothing.
class ToolViewSurface extends StatelessWidget {
  const ToolViewSurface({
    super.key,
    required this.view,
    required this.call,
    required this.status,
    this.output = '',
    required this.surfaceKey,
    this.conversationId,
  });

  /// The conversation the row is in: its actions go there, under [surfaceKey].
  final String? conversationId;

  /// The row's item key, or `tool:<callId>` for a live call not held yet; null: its actions
  /// send nothing.
  final String? surfaceKey;

  final UiToolView view;

  /// The call: its arguments and its details (live or final).
  final UiToolCall call;

  /// `pending`, `running`, `sleeping`, `waiting`, `done` or `error`.
  final String status;

  /// The call's text output.
  final String output;

  @override
  Widget build(BuildContext context) {
    final components = decodeOrNull(view.componentsJson);
    if (components is! List) return const SizedBox.shrink();
    return SurfaceView(
      messages: [
        {
          'version': '1.0',
          'createSurface': {
            'surfaceId': 'tool-view',
            'catalogId': BasicCatalog.v1_0Id,
            'components': components,
            'dataModel': {
              'args': ?decodeOrNull(call.argsJson),
              'details': ?decodeOrNull(call.detailsJson),
              'output': output,
              'status': status,
            },
          },
        },
      ],
      framed: false,
      surfaceKey: surfaceKey,
      conversationId: conversationId,
    );
  }
}
