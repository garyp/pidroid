import 'dart:async';

// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../gateway/gateway.dart';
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
  });

  final UiJsBuildStatus status;

  /// Called by the Retry button (shown only for a failure the core calls retryable).
  final VoidCallback onRetry;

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
                    else
                      const Text(
                        'Trying again will not help. Reinstall PiDroid, or delete '
                        "its data in Android's app settings.",
                      ),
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
      });
      return;
    }
    setState(() => _status = s);
    if (!_shown && _timer == null) {
      _timer = Timer(widget.delay, () {
        _timer = null;
        if (mounted && _status != null) setState(() => _shown = true);
      });
    }
  }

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
            child: FirstBuildScreen(status: status, onRetry: _retry),
          ),
      ],
    );
  }
}
