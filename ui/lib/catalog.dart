import 'package:a2ui_core/a2ui_core.dart' show ComponentNode;
import 'package:a2ui_flutter/a2ui_flutter.dart';
import 'package:a2ui_flutter/basic_catalog.dart';
import 'package:flutter/gestures.dart';
// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import 'agent_frame.dart';

/// The PiDroid catalog: the v1.0 basic catalog, under its own id, with every component that
/// could reach the network or draw outside the surface replaced (same name, schema, allowed
/// parents and children):
///
/// - `Image`, `Video`, `AudioPlayer`: placeholders that load nothing (spec §7.3: no network
///   from the renderer; egress-backed media arrive in 1d).
/// - `Modal`: its content opens inline under the trigger, not in a sheet or dialog on the
///   root overlay, so it stays inside the [AgentContentFrame] and cannot cover trusted UI.
///   Upstream's Modal hosted in a per-surface `Overlay` inside the frame was tried
///   (2026-11-27): its sheet and barrier stay in the frame, but its `PopScope` takes over the
///   trusted page route's back (`popDisposition` becomes `doNotPop`) and its
///   `Semantics(scopesRoute, namesRoute)` announces agent content as a dialog, so it is not
///   used.
/// - `DateTimeInput`: a read-only field, not a picker dialog on the root navigator.
/// - `Button`: a failing check's message shows under the button, not in a [Tooltip]
///   (overlay).
///
/// The basic catalog's functions (`formatNumber`, `formatCurrency`, `formatDate`, …) format
/// for [locale], a BCP 47 tag (upstream `basicCatalog(locale:)`; a tag intl has no data for
/// falls back to `en-US`). `openUrl` is unset, so it always fails.
CatalogImplementation pidroidCatalog({String locale = 'en-US'}) {
  final basic = basicCatalog(locale: locale);
  ComponentImplementation replace(
    ComponentImplementation c,
    ComponentWidgetBuilder builder,
  ) => ComponentImplementation(
    name: c.name,
    schema: c.schema,
    allowedParents: c.allowedParents,
    allowedChildren: c.allowedChildren,
    builder: builder,
  );
  ComponentWidgetBuilder media(String name, IconData icon) =>
      (context, node, props, buildChild) {
        if ((props.string('url') ?? '').isEmpty) return const SizedBox.shrink();
        final description = props.string('description') ?? '';
        return MediaPlaceholder(
          icon: icon,
          label: description.isEmpty ? name : description,
        );
      };
  final builders = <String, ComponentWidgetBuilder>{
    'Image': media('Image', Icons.broken_image_outlined),
    'Video': media('Video', Icons.videocam_off_outlined),
    'AudioPlayer': media('AudioPlayer', Icons.music_off_outlined),
    'Modal': _buildInlineModal,
    'DateTimeInput': _buildReadOnlyDateTime,
    'Button': _buildButton,
  };
  return CatalogImplementation(
    id: basic.id,
    components: [
      for (final c in basic.components.values)
        if (builders[c.name] case final builder?) replace(c, builder) else c,
    ],
    functions: basic.functions.values.toList(),
    schemaId: basic.schemaId,
    title: basic.title,
    description: basic.description,
    protocolVersion: basic.protocolVersion,
    instructions: basic.instructions,
    definitions: basic.definitions,
  );
}

/// `Button` as the basic catalog builds it, except that a failing check's message shows
/// under the disabled button instead of in a tooltip.
Widget _buildButton(
  BuildContext context,
  ComponentNode<ComponentImplementation> node,
  ComponentProps props,
  ChildWidgetBuilder buildChild,
) {
  final child = props.child('child');
  final Widget label = child == null
      ? const SizedBox.shrink()
      : buildChild(child);
  final VoidCallback? onPressed = props.isValid ? props.action('action') : null;
  final Widget button = switch (props.string('variant')) {
    'primary' => FilledButton(onPressed: onPressed, child: label),
    'borderless' => TextButton(onPressed: onPressed, child: label),
    _ => OutlinedButton(onPressed: onPressed, child: label),
  };
  final reason = props.isValid ? null : props.validationErrors.firstOrNull;
  if (reason == null) return button;
  final theme = Theme.of(context);
  return Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      button,
      Text(
        reason,
        style: theme.textTheme.bodySmall?.copyWith(
          color: theme.colorScheme.error,
        ),
      ),
    ],
  );
}

/// `DateTimeInput` shown read-only: its `label` over its `value`, formatted for the locale.
/// Picking a value needs a dialog on the root navigator, outside the agent's frame; inputs
/// do nothing in 1c anyway (actions are inert).
Widget _buildReadOnlyDateTime(
  BuildContext context,
  ComponentNode<ComponentImplementation> node,
  ComponentProps props,
  ChildWidgetBuilder buildChild,
) {
  final time = props.boolean('enableTime') ?? false;
  final date = (props.boolean('enableDate') ?? false) || !time;
  final value = props.string('value') ?? '';
  final moment =
      (DateTime.tryParse(value) ?? DateTime.tryParse('1970-01-01T$value'))
          ?.toLocal();
  final localizations = MaterialLocalizations.of(context);
  final display = moment == null
      ? value
      : [
          if (date) localizations.formatShortDate(moment),
          if (time)
            localizations.formatTimeOfDay(
              TimeOfDay.fromDateTime(moment),
              alwaysUse24HourFormat: MediaQuery.alwaysUse24HourFormatOf(
                context,
              ),
            ),
        ].join(' ');
  return LimitedBox(
    maxWidth: 320,
    child: InputDecorator(
      isEmpty: display.isEmpty,
      decoration: InputDecoration(
        enabled: false,
        labelText: props.string('label'),
        errorText: props.validationErrors.firstOrNull,
        border: const OutlineInputBorder(),
        suffixIcon: Icon(date ? Icons.calendar_today : Icons.access_time),
      ),
      child: Text(display),
    ),
  );
}

/// `Modal` opened inline: tapping the `trigger` shows the `content` below it, inside the
/// surface (and so inside its [AgentContentFrame]); tapping again, or **Close**, hides it.
Widget _buildInlineModal(
  BuildContext context,
  ComponentNode<ComponentImplementation> node,
  ComponentProps props,
  ChildWidgetBuilder buildChild,
) {
  final trigger = props.child('trigger');
  if (trigger == null) return const SizedBox.shrink();
  return _InlineModal(
    trigger: trigger,
    content: props.child('content'),
    buildChild: buildChild,
  );
}

class _InlineModal extends StatefulWidget {
  const _InlineModal({
    required this.trigger,
    required this.content,
    required this.buildChild,
  });

  final ComponentNode<ComponentImplementation> trigger;
  final ComponentNode<ComponentImplementation>? content;
  final ChildWidgetBuilder buildChild;

  @override
  State<_InlineModal> createState() => _InlineModalState();
}

class _InlineModalState extends State<_InlineModal> {
  bool _open = false;

  void _toggle() {
    if (!_open && !ComponentProps(widget.trigger.props.peek()).isValid) return;
    setState(() => _open = !_open);
  }

  @override
  Widget build(BuildContext context) {
    final content = widget.content;
    final scheme = Theme.of(context).colorScheme;
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        // Sees the tap even when the trigger's own button wins it.
        RawGestureDetector(
          behavior: HitTestBehavior.translucent,
          gestures: {
            _SimultaneousTap:
                GestureRecognizerFactoryWithHandlers<_SimultaneousTap>(
                  _SimultaneousTap.new,
                  (recognizer) => recognizer.onTap = _toggle,
                ),
          },
          child: widget.buildChild(widget.trigger),
        ),
        if (_open)
          Container(
            margin: const EdgeInsets.only(top: 4),
            decoration: BoxDecoration(
              border: Border.all(color: scheme.outlineVariant),
              borderRadius: BorderRadius.circular(8),
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Align(
                  alignment: AlignmentDirectional.centerEnd,
                  child: IconButton(
                    tooltip: 'Close',
                    icon: const Icon(Icons.close),
                    onPressed: () => setState(() => _open = false),
                  ),
                ),
                if (content != null)
                  Padding(
                    padding: const EdgeInsets.fromLTRB(12, 0, 12, 12),
                    child: widget.buildChild(content),
                  ),
              ],
            ),
          ),
      ],
    );
  }
}

/// A tap recognizer that still reports its tap when another recognizer wins the arena after
/// the pointer is up (as the basic `Modal` does).
class _SimultaneousTap extends TapGestureRecognizer {
  @override
  void rejectGesture(int pointer) {
    if (state == GestureRecognizerState.ready) {
      acceptGesture(pointer);
    } else {
      super.rejectGesture(pointer);
    }
  }
}

/// What a surface's media shows in place of a remote URL: a grey box with an icon and the
/// component's description (or its name).
class MediaPlaceholder extends StatelessWidget {
  const MediaPlaceholder({super.key, required this.icon, required this.label});

  final IconData icon;
  final String label;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Container(
      padding: const EdgeInsets.all(8),
      decoration: BoxDecoration(
        color: scheme.surfaceContainerHighest,
        borderRadius: BorderRadius.circular(4),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Icon(icon, size: 20, color: scheme.onSurfaceVariant),
          const SizedBox(width: 8),
          Flexible(
            child: Text(
              label,
              style: TextStyle(color: scheme.onSurfaceVariant),
            ),
          ),
        ],
      ),
    );
  }
}
