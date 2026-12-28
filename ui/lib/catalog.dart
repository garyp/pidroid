import 'package:a2ui_core/a2ui_core.dart' show ComponentNode, OpenUrlCallback;
import 'package:a2ui_flutter/a2ui_flutter.dart';
import 'package:a2ui_flutter/basic_catalog.dart';
import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';

import 'agent_frame.dart';
import 'gateway/gateway.dart';
import 'host.dart';
import 'media/pidroid_image.dart';
import 'media/pidroid_media_player.dart';
import 'src/rust/ui/api/types.dart';

/// What every surface needs from the app: the [gateway] (media, links) and how a surface's
/// `openUrl` opens a link ([openUrl], the shell's `openSurfaceLink`). The pages that show
/// surfaces (Home, the conversation) put one above them; each `SurfaceView` builds its
/// catalog from it.
class SurfaceServices extends InheritedWidget {
  const SurfaceServices({
    super.key,
    required this.gateway,
    required this.host,
    required this.openUrl,
    required super.child,
  });

  final Gateway gateway;

  /// The host, for the model picker's route to Providers (sign-in) from a surface's action.
  final Host host;
  final OpenUrlCallback openUrl;

  static SurfaceServices of(BuildContext context) {
    final services = context
        .dependOnInheritedWidgetOfExactType<SurfaceServices>();
    if (services == null) {
      throw FlutterError('A surface needs a SurfaceServices above it.');
    }
    return services;
  }

  @override
  bool updateShouldNotify(SurfaceServices oldWidget) =>
      gateway != oldWidget.gateway || openUrl != oldWidget.openUrl;
}

/// The PiDroid catalog, built for each surface host: the v1.0 basic catalog, under its own
/// id, with these components replaced (same name, schema, allowed parents and children):
///
/// - `Image`, `Video`, `AudioPlayer`: their sources are staged by Rust through [gateway]
///   (fs grants, egress with `net:` grants; images re-encoded by the isolated converter) and
///   shown from the local file ([PidroidImage], [PidroidMediaPlayer]). Flutter fetches
///   nothing (spec §7.3).
/// - `Modal`: its content opens inline under the trigger, not in a sheet or dialog on the
///   root overlay, so it stays inside the [AgentContentFrame] and cannot cover trusted UI.
///   Upstream's Modal hosted in a per-surface `Overlay` inside the frame was tried
///   (2026-11-27): its sheet and barrier stay in the frame, but its `PopScope` takes over the
///   trusted page route's back (`popDisposition` becomes `doNotPop`) and its
///   `Semantics(scopesRoute, namesRoute)` announces agent content as a dialog, so it is not
///   used.
/// - `Button`: a failing check's message shows under the button, not in a [Tooltip]
///   (overlay).
///
/// `DateTimeInput` is upstream's, picker included (owner, 1d-R11): its Material
/// `DatePickerDialog`/`TimePickerDialog` carries no agent text (only the initial date and the
/// range), and opens on the root navigator. Without `min`/`max` upstream spans year 1 to 9999,
/// and Flutter's `YearPicker` scrolls to the initial year by a fixed row height that ignores
/// text scaling, so it opened around 1906. [boundedDateTimeInput] defaults the range to
/// today ± [dateRangeYears].
///
/// The basic catalog's functions (`formatNumber`, `formatCurrency`, `formatDate`, …) format
/// for [locale], a BCP 47 tag (upstream `basicCatalog(locale:)`; a tag intl has no data for
/// falls back to `en-US`). `openUrl` calls [openUrl] with what a2ui_core has already checked
/// (the `http`, `https`, `mailto` and `tel` schemes, within a user activation:
/// `a2ui_core-0.12.0/lib/src/basic_catalog/function_support.dart`); PiDroid re-checks neither
/// and refuses no scheme: every link goes to Rust and the approval card (1d-R28).
CatalogImplementation pidroidCatalog({
  required OpenUrlCallback openUrl,
  required Gateway gateway,
  required String locale,
}) {
  final basic = basicCatalog(locale: locale, openUrl: openUrl);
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
  // Upstream's builders (`image.dart`, `video.dart`, `audio_player.dart`) with PiDroid's
  // sources.
  Widget image(
    BuildContext context,
    ComponentNode<ComponentImplementation> node,
    ComponentProps props,
    ChildWidgetBuilder buildChild,
  ) => PidroidImage(
    src: props.string('url') ?? '',
    gateway: gateway,
    description: props.string('description'),
    fit: props.string('fit'),
    variant: props.string('variant'),
  );
  Widget video(
    BuildContext context,
    ComponentNode<ComponentImplementation> node,
    ComponentProps props,
    ChildWidgetBuilder buildChild,
  ) {
    final url = props.string('url') ?? '';
    if (!acceptableMediaUrl(url)) return const SizedBox.shrink();
    return LimitedBox(
      maxWidth: 300,
      child: PidroidMediaPlayer(
        src: url,
        gateway: gateway,
        kind: UiMediaKind.video,
        posterSrc: props.string('posterUrl'),
      ),
    );
  }

  Widget audio(
    BuildContext context,
    ComponentNode<ComponentImplementation> node,
    ComponentProps props,
    ChildWidgetBuilder buildChild,
  ) {
    final url = props.string('url') ?? '';
    if (!acceptableMediaUrl(url)) return const SizedBox.shrink();
    final description = props.string('description');
    return LimitedBox(
      maxWidth: 300,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 4,
        children: [
          if (description != null && description.isNotEmpty)
            Text(description, style: Theme.of(context).textTheme.bodySmall),
          PidroidMediaPlayer(
            src: url,
            gateway: gateway,
            kind: UiMediaKind.audio,
          ),
        ],
      ),
    );
  }

  final builders = <String, ComponentWidgetBuilder>{
    'Image': image,
    'Video': video,
    'AudioPlayer': audio,
    'Modal': _buildInlineModal,
    'Button': _buildButton,
    'DateTimeInput': boundedDateTimeInput(
      basic.components['DateTimeInput']!.builder,
    ),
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

/// Years before and after today that a DateTimeInput without `min`/`max` spans.
const dateRangeYears = 100;

/// Upstream's DateTimeInput [upstream] with `min`/`max` defaulted (when absent, for a date input)
/// to today ± [dateRangeYears], as `YYYY-MM-DD`.
ComponentWidgetBuilder boundedDateTimeInput(
  ComponentWidgetBuilder upstream, {
  DateTime Function() now = DateTime.now,
}) => (context, node, props, buildChild) {
  final time = props.boolean('enableTime') ?? false;
  final date = (props.boolean('enableDate') ?? false) || !time;
  if (!date) return upstream(context, node, props, buildChild);
  final today = now();
  String ymd(int year) =>
      DateTime(year, today.month, today.day).toIso8601String().substring(0, 10);
  return upstream(
    context,
    node,
    ComponentProps({
      ...props,
      if (props.string('min') == null) 'min': ymd(today.year - dateRangeYears),
      if (props.string('max') == null) 'max': ymd(today.year + dateRangeYears),
    }),
    buildChild,
  );
};

/// How strongly a disabled button's label shows (Material's disabled content opacity).
const disabledLabelOpacity = 0.38;

/// `Button` as the basic catalog builds it, except that a failing check's message shows
/// under the disabled button instead of in a tooltip, and a disabled button's label is greyed:
/// the label is a component of its own, whose text colour the button's style does not reach.
Widget _buildButton(
  BuildContext context,
  ComponentNode<ComponentImplementation> node,
  ComponentProps props,
  ChildWidgetBuilder buildChild,
) {
  final child = props.child('child');
  final VoidCallback? onPressed = props.isValid ? props.action('action') : null;
  final Widget label = Opacity(
    opacity: onPressed == null ? disabledLabelOpacity : 1,
    child: child == null ? const SizedBox.shrink() : buildChild(child),
  );
  final Widget button = switch (props.string('variant')) {
    'primary' => FilledButton(onPressed: onPressed, child: label),
    'borderless' => TextButton(onPressed: onPressed, child: label),
    _ => OutlinedButton(onPressed: onPressed, child: label),
  };
  final reason = props.isValid ? null : props.validationErrors.firstOrNull;
  // A blank message disables the button quietly.
  if (reason == null || reason.trim().isEmpty) return button;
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
    // Where the width is unbounded (a sideways-scrolling row), the stretch is to the screen's.
    return LimitedBox(
      maxWidth: MediaQuery.sizeOf(context).width,
      child: _body(content, scheme),
    );
  }

  Widget _body(
    ComponentNode<ComponentImplementation>? content,
    ColorScheme scheme,
  ) {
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
