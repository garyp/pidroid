import 'dart:async';

// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../gateway/gateway.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';

/// How long the load of PiDroid's JavaScript must stay busy before [FirstBuildGate] shows
/// [FirstBuildScreen]: a start that finds its build in the cache takes far less, and never
/// flashes the screen.
const firstBuildDelay = Duration(milliseconds: 300);

/// What the user sees while PiDroid prepares its JavaScript for this phone (the first start
/// after an install or an update builds it; later starts read it from a cache): the step it is
/// on, or, when it failed, why, with a Retry button when trying again can help.
class FirstBuildScreen extends StatelessWidget {
  const FirstBuildScreen({
    super.key,
    required this.status,
    required this.onRetry,
    this.onGoBack,
    this.goBackError,
  });

  final UiJsBuildStatus status;

  /// Called by the Retry button (shown only for a failure the core calls retryable).
  final VoidCallback onRetry;

  /// Called by the "Go back to the original code" button, shown on a failure while saved changes to
  /// PiDroid's own code are active (null: none are, or this is not a failure). Rollback must stay
  /// reachable from here, because this screen covers Settings.
  final VoidCallback? onGoBack;

  /// Why going back failed, shown under the button.
  final String? goBackError;

  /// The line under the title while building: `Preparing PiDroid for this phone: bundling…`.
  static String phaseText(UiJsBuildStatus status) =>
      'Preparing PiDroid for this phone: ${status.phase}…';

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final failed = status.state == UiJsBuildState.failed;
    return Scaffold(
      body: SafeArea(
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: Center(
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 480),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  if (failed) ...[
                    Text(
                      "PiDroid couldn't get ready.",
                      style: theme.textTheme.titleMedium,
                    ),
                    const SizedBox(height: 12),
                    SelectableText(
                      status.message,
                      style: TextStyle(color: theme.colorScheme.error),
                    ),
                    const SizedBox(height: 16),
                    if (status.retryable)
                      FilledButton(
                        onPressed: onRetry,
                        child: const Text('Retry'),
                      )
                    else if (onGoBack != null)
                      const Text(
                        'Trying again will not help, but going back to the original '
                        'code can. Your conversations and settings are kept.',
                      )
                    else
                      const Text(
                        'Trying again will not help. Reinstall PiDroid, or delete '
                        "its data in Android's app settings.",
                      ),
                    if (onGoBack != null) ...[
                      const SizedBox(height: 16),
                      if (status.retryable)
                        OutlinedButton(
                          onPressed: onGoBack,
                          child: const Text('Go back to the original code'),
                        )
                      else
                        FilledButton(
                          onPressed: onGoBack,
                          child: const Text('Go back to the original code'),
                        ),
                      if (goBackError != null) ...[
                        const SizedBox(height: 8),
                        SelectableText(
                          goBackError!,
                          style: TextStyle(color: theme.colorScheme.error),
                        ),
                      ],
                    ],
                  ] else ...[
                    Text(phaseText(status), style: theme.textTheme.titleMedium),
                    const SizedBox(height: 16),
                    const LinearProgressIndicator(),
                    const SizedBox(height: 16),
                    const Text(
                      'This happens once after PiDroid is installed or updated, '
                      'and takes under half a minute.',
                    ),
                  ],
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// Shows [child], and [FirstBuildScreen] over it while `Gateway.jsBuildStatus` has not been
/// idle for more than [delay]. With no core attached (the stream fails) it shows only [child].
class FirstBuildGate extends StatefulWidget {
  const FirstBuildGate({
    super.key,
    required this.gateway,
    required this.child,
    this.delay = firstBuildDelay,
  });

  final Gateway gateway;
  final Widget child;
  final Duration delay;

  @override
  State<FirstBuildGate> createState() => _FirstBuildGateState();
}

class _FirstBuildGateState extends State<FirstBuildGate> {
  StreamSubscription<UiJsBuildStatus>? _sub;
  Timer? _timer;
  UiJsBuildStatus? _status;
  bool _shown = false;

  /// Whether saved changes to PiDroid's own code are active, asked of the core once per failure.
  bool _overlayActive = false;
  bool _overlayAsked = false;
  String? _goBackError;

  @override
  void initState() {
    super.initState();
    _sub = widget.gateway.jsBuildStatus().listen(
      _onStatus,
      onError: (Object _) {},
    );
  }

  @override
  void dispose() {
    _sub?.cancel();
    _timer?.cancel();
    super.dispose();
  }

  void _onStatus(UiJsBuildStatus s) {
    if (s.state == UiJsBuildState.idle) {
      _timer?.cancel();
      _timer = null;
      setState(() {
        _status = null;
        _shown = false;
        _overlayActive = false;
        _overlayAsked = false;
        _goBackError = null;
      });
      return;
    }
    setState(() => _status = s);
    if (s.state == UiJsBuildState.failed) {
      _askOverlay();
    } else {
      _overlayAsked = false;
    }
    if (!_shown && _timer == null) {
      _timer = Timer(widget.delay, () {
        _timer = null;
        if (mounted && _status != null) setState(() => _shown = true);
      });
    }
  }

  Future<void> _askOverlay() async {
    if (_overlayAsked) return;
    _overlayAsked = true;
    try {
      final all = await widget.gateway.jsGenerations();
      if (mounted) setState(() => _overlayActive = all.any((g) => g.active));
    } catch (_) {
      // Unknown: the screen shows what it showed before.
    }
  }

  Future<void> _goBack() async {
    setState(() => _goBackError = null);
    try {
      await widget.gateway.setJsGeneration(null);
    } on Object catch (e) {
      if (mounted) setState(() => _goBackError = _describe(e));
      return;
    }
    if (mounted) setState(() => _overlayActive = false);
    await _retry();
  }

  static String _describe(Object e) =>
      e is UiError ? e.message : "PiDroid couldn't go back: $e";

  Future<void> _retry() async {
    try {
      await widget.gateway.retryJsBuild();
    } catch (_) {
      // The status stream shows the outcome; a failed call changes nothing here.
    }
  }

  @override
  Widget build(BuildContext context) {
    final status = _status;
    return Stack(
      fit: StackFit.passthrough,
      children: [
        widget.child,
        if (_shown && status != null)
          Positioned.fill(
            child: FirstBuildScreen(
              status: status,
              onRetry: _retry,
              onGoBack: status.state == UiJsBuildState.failed && _overlayActive
                  ? _goBack
                  : null,
              goBackError: _goBackError,
            ),
          ),
      ],
    );
  }
}
